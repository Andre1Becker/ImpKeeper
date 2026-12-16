use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use serde_json::Value;
use thiserror::Error;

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
#[derive(Debug, Clone)]
pub struct Redactor {
    secrets: Vec<String>,
}

impl Redactor {
    pub fn new<I, S>(inputs: I) -> Result<Self, RedactionError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut secrets: Vec<String> = Vec::new();
        for secret in inputs {
            let secret: String = secret.into();
            if secret.is_empty() {
                return Err(RedactionError::EmptySecret);
            }
            // Register the raw secret plus common encodings so encoded echoes
            // are redacted too. Encoded variants shorter than 6 bytes are
            // skipped to avoid over-redacting very short secrets.
            for variant in encoded_variants(&secret) {
                if !secrets.contains(&variant) {
                    secrets.push(variant);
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
            secrets: Vec::new(),
        }
    }

    pub fn redact_str(&self, input: &str) -> String {
        let mut out = input.to_string();
        for secret in &self.secrets {
            if out.contains(secret) {
                out = out.replace(secret, REDACTED);
            }
        }
        out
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
fn encoded_variants(secret: &str) -> Vec<String> {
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
    use serde_json::json;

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
