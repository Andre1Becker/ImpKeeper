use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use serde_json::Value;
use thiserror::Error;
use zeroize::{Zeroize as _, Zeroizing};

pub const REDACTED: &str = "[REDACTED]";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RedactionError {
    #[error("redaction secret must not be empty")]
    EmptySecret,
    #[error("payload redaction failed")]
    Failed,
}

/// Redacts registered secret values before persistence, streaming, export and
/// telemetry. Fail-closed: construction rejects empty secrets and any error
/// aborts the caller's write transaction.
#[derive(Clone)]
pub struct Redactor {
    secrets: Zeroizing<Vec<String>>,
}

impl std::fmt::Debug for Redactor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Redactor").finish_non_exhaustive()
    }
}

impl Redactor {
    pub fn new<I, S>(inputs: I) -> Result<Self, RedactionError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut secrets = Zeroizing::new(Vec::new());
        for secret in inputs {
            let secret = Zeroizing::new(secret.into());
            if secret.is_empty() {
                return Err(RedactionError::EmptySecret);
            }
            // Register the raw secret plus common encodings so encoded echoes
            // are redacted too. Encoded variants shorter than 6 bytes are
            // skipped to avoid over-redacting very short secrets.
            for mut variant in encoded_variants(&secret) {
                if !secrets.contains(&variant) {
                    secrets.push(variant);
                } else {
                    variant.zeroize();
                }
            }
        }
        // Longest first so a secret containing another secret is replaced as a
        // whole rather than partially leaked.
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Ok(Self { secrets })
    }

    pub fn empty() -> Self {
        Self {
            secrets: Zeroizing::new(Vec::new()),
        }
    }

    pub fn redact_str(&self, input: &str) -> String {
        Self::redact_with(input, self.secrets.iter().map(String::as_str))
    }

    /// Apply both sets longest-first without cloning either set of secrets.
    pub fn redact_str_with(&self, scoped: &Self, input: &str) -> String {
        let mut secrets: Vec<&str> = self
            .secrets
            .iter()
            .chain(scoped.secrets.iter())
            .map(String::as_str)
            .collect();
        secrets.sort_unstable_by_key(|secret| std::cmp::Reverse(secret.len()));
        Self::redact_with(input, secrets)
    }

    pub fn contains_secret(&self, input: &str) -> bool {
        self.secrets.iter().any(|secret| input.contains(secret))
    }

    fn redact_with<'a>(input: &str, secrets: impl IntoIterator<Item = &'a str>) -> String {
        let mut out = Zeroizing::new(input.to_string());
        for secret in secrets {
            if out.contains(secret) {
                out = Zeroizing::new(out.replace(secret, REDACTED));
            }
        }
        std::mem::take(&mut *out)
    }

    pub fn redact_json(&self, value: &Value) -> Result<Value, RedactionError> {
        Ok(self.redact_value(value))
    }

    fn redact_value(&self, value: &Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.redact_str(s)),
            Value::Array(items) => {
                Value::Array(items.iter().map(|v| self.redact_value(v)).collect())
            }
            Value::Object(map) => {
                let mut out = serde_json::Map::with_capacity(map.len());
                for (key, val) in map {
                    let key = self.redact_str(key);
                    out.insert(key, self.redact_value(val));
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }
}

/// Redaction of text that arrives in pieces: holds back the longest tail that
/// could still be the start of a secret, so none is released in two halves.
pub struct StreamRedactor<'a> {
    redactor: &'a Redactor,
    pending: Zeroizing<String>,
}

impl<'a> StreamRedactor<'a> {
    pub fn new(redactor: &'a Redactor) -> Self {
        Self {
            redactor,
            pending: Zeroizing::new(String::new()),
        }
    }

    /// The text that is safe to release after `piece`.
    pub fn push(&mut self, piece: &str) -> String {
        self.pending.push_str(piece);
        // Decided on the unredacted text: replacing a short secret first would
        // release it and then leak the rest of a longer one that starts alike.
        let raw = self.pending.as_bytes();
        let secrets = &self.redactor.secrets;
        let hold = secrets
            .iter()
            .filter_map(|secret| {
                (1..secret.len().min(raw.len() + 1))
                    .rev()
                    .find(|&n| raw.ends_with(&secret.as_bytes()[..n]))
            })
            .max()
            .unwrap_or(0);
        let mut cut = raw.len() - hold;
        // A complete secret across the cut stays held as a whole.
        while let Some(start) = secrets
            .iter()
            .filter_map(|secret| {
                (cut.saturating_sub(secret.len() - 1)..cut).find(|&start| {
                    start + secret.len() > cut && raw[start..].starts_with(secret.as_bytes())
                })
            })
            .min()
        {
            cut = start;
        }
        let released = self.redactor.redact_str(&self.pending[..cut]);
        self.pending = Zeroizing::new(self.pending[cut..].to_string());
        released
    }

    /// Releases the held tail once no more text can follow.
    pub fn finish(&mut self) -> String {
        let rest = self.redactor.redact_str(&self.pending);
        self.pending = Zeroizing::new(String::new());
        rest
    }
}

/// Boundary used by persistence and export code. A failing implementation
/// must abort the surrounding transaction/export instead of writing raw data.
pub trait PayloadRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError>;
}

impl PayloadRedactor for Redactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        self.redact_json(value)
    }
}

/// Raw secret plus base64/hex/percent encodings. Formatting variants are
/// added only when they differ from the raw value.
pub fn encoded_variants(secret: &str) -> Vec<String> {
    let bytes = secret.as_bytes();
    let mut variants = vec![secret.to_string()];
    if bytes.len() >= 6 {
        for encoded in [
            STANDARD.encode(bytes),
            STANDARD_NO_PAD.encode(bytes),
            URL_SAFE.encode(bytes),
            URL_SAFE_NO_PAD.encode(bytes),
            hex::encode(bytes),
            hex::encode_upper(bytes),
        ] {
            if encoded != secret {
                variants.push(encoded);
            }
        }
        let percent: String = bytes.iter().map(|b| format!("%{:02X}", b)).collect();
        variants.push(percent);
        let percent_lower: String = bytes.iter().map(|b| format!("%{:02x}", b)).collect();
        variants.push(percent_lower);
    }
    variants
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_redaction_never_releases_a_split_secret() {
        let redactor = Redactor::new(["canary-secret"]).expect("redactor");
        let mut stream = StreamRedactor::new(&redactor);
        let first = stream.push("key: cana");
        let mut out = first.clone() + &stream.push("ry-secret done can");
        out += &stream.finish();
        assert_eq!(first, "key: ");
        assert_eq!(out, format!("key: {REDACTED} done can"));
    }
    use serde_json::json;

    #[test]
    fn stream_redaction_handles_secrets_that_prefix_or_overlap_each_other() {
        let redactor = Redactor::new(["canary", "canary-long", "ry-x"]).expect("redactor");
        for input in [
            "a canary-long b",
            "a canary b",
            "canary",
            "a canary-x",
            "canary-lon",
        ] {
            for split in 0..=input.len() {
                let mut stream = StreamRedactor::new(&redactor);
                let mut out = stream.push(&input[..split]);
                out += &stream.push(&input[split..]);
                out += &stream.finish();
                assert_eq!(out, redactor.redact_str(input), "{input} at {split}");
            }
        }
    }

    #[test]
    fn nested_payloads_are_redacted_before_write() {
        let redactor = Redactor::new(["CANARY_SECRET_B_1234"]).expect("redactor");
        let payload = json!({
            "message": "token=CANARY_SECRET_B_1234",
            "nested": {"list": ["CANARY_SECRET_B_1234", 7, true]},
            "CANARY_SECRET_B_1234": "key"
        });
        let redacted = redactor.redact_json(&payload).expect("redact");
        let text = redacted.to_string();
        assert!(!text.contains("CANARY_SECRET_B_1234"));
        assert!(text.contains(REDACTED));
    }

    #[test]
    fn empty_secret_is_rejected() {
        assert!(matches!(
            Redactor::new([""]),
            Err(RedactionError::EmptySecret)
        ));
    }

    #[test]
    fn scoped_and_configured_redactions_apply_longest_first_and_hide_debug_values() {
        let canary = "SYNTHETIC_CORE_REDACTOR_V3";
        let around = format!("prefix:{canary}:suffix");
        let configured = Redactor::new([around.as_str(), "SYNTHETIC_CORE"]).unwrap();
        let scoped = Redactor::new([canary]).unwrap();
        assert_eq!(
            configured.redact_str_with(&scoped, &format!("{around}/{canary}/keep")),
            "[REDACTED]/[REDACTED]/keep"
        );
        assert!(!format!("{scoped:?}").contains(canary));
    }

    #[test]
    fn encoded_secret_variants_are_redacted() {
        let secret = "CANARY_SECRET_B_1234";
        let redactor = Redactor::new([secret]).expect("redactor");
        let encoded = [
            STANDARD.encode(secret),
            STANDARD_NO_PAD.encode(secret),
            URL_SAFE_NO_PAD.encode(secret),
            hex::encode(secret),
            hex::encode_upper(secret),
        ];
        for variant in encoded {
            assert_ne!(variant, secret);
            let out = redactor.redact_str(&format!("prefix-{variant}-suffix"));
            assert!(
                !out.contains(&variant),
                "encoded variant leaked: {variant} -> {out}"
            );
            assert!(out.contains(REDACTED));
        }
    }
}
