//! Discovery of public OAuth client identifiers from locally installed harness
//! applications (Hermes, TokenApp, Gemini CLI / Antigravity artifacts) and the
//! fixed resolution chain: environment override → local application source →
//! embedded public default.
//!
//! The identifiers are public OAuth client ids (and, for the Google desktop
//! client, its public installed-app client secret); they are not credentials of
//! the owner's account. Discovery never reads token files, credentials or
//! account data — only the public client configuration of installed apps.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::subscription::SubscriptionRoute;

/// Maximum bytes read from one candidate source file.
const MAX_SOURCE_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum directory entries visited during one root scan.
const MAX_VISITED_ENTRIES: usize = 20_000;
/// Maximum directory depth visited during one root scan.
const MAX_SCAN_DEPTH: usize = 10;
/// Known application source file names that carry the public client config.
const SOURCE_FILE_NAMES: [&str; 3] = [
    "auth_constants.py",
    "anthropic_credentials.py",
    "OAuthProvider.kt",
];

/// Resolved public OAuth client configuration for one subscription route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedClient {
    pub client_id: String,
    pub client_secret: Option<String>,
    /// Human-readable, secret-free origin of the resolution (`env:<NAME>`,
    /// `local:<path> (<app>)` or `builtin`).
    pub source: String,
}

fn valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    match bytes.next() {
        Some(byte) if byte.is_ascii_uppercase() => {}
        _ => return false,
    }
    name.len() <= 64
        && bytes.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn valid_client_id_text(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

fn valid_secret_text(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

/// Extract the quoted string assigned to `key` (`KEY = "value"` or
/// `KEY: "value"`).
fn assigned_quoted(text: &str, key: &str) -> Option<String> {
    let mut rest = text;
    while let Some(position) = rest.find(key) {
        let after = &rest[position + key.len()..];
        let trimmed = after.trim_start_matches([' ', '\t']);
        let Some(after_sep) = trimmed
            .strip_prefix('=')
            .or_else(|| trimmed.strip_prefix(':'))
        else {
            rest = after;
            continue;
        };
        let value_part = after_sep.trim_start();
        let Some(after_quote) = value_part.strip_prefix('"') else {
            rest = after;
            continue;
        };
        let end = after_quote.find('"')?;
        return Some(after_quote[..end].to_string());
    }
    None
}

fn quoted_after_key_within(text: &str, anchor: &str, key: &str, window: usize) -> Option<String> {
    let anchor_position = text.find(anchor)?;
    let window_end = (anchor_position + window).min(text.len());
    let slice = &text[anchor_position..window_end];
    assigned_quoted(slice, key)
}

fn token_with_prefix<'a>(text: &'a str, prefix: &str, min_suffix: usize) -> Option<&'a str> {
    for (position, _) in text.match_indices(prefix) {
        let rest = &text[position + prefix.len()..];
        let suffix_len = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
            .count();
        if suffix_len >= min_suffix {
            return Some(&text[position..position + prefix.len() + suffix_len]);
        }
    }
    None
}

fn valid_uuid_shape(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

/// Decode a standard or url-safe base64 string (padding optional).
fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut accumulator: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::new();
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => continue,
            _ => return None,
        };
        accumulator = (accumulator << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((accumulator >> bits) & 0xff) as u8);
            accumulator &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn google_client_id(text: &str) -> Option<String> {
    let prefix = "1071006060591-";
    let suffix = ".apps.googleusercontent.com";
    for (position, _) in text.match_indices(prefix) {
        let rest = &text[position + prefix.len()..];
        let label_len = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            .count();
        if label_len >= 8 {
            let end = position + prefix.len() + label_len;
            if text[end..].starts_with(suffix) {
                return Some(text[position..end + suffix.len()].to_string());
            }
        }
    }
    None
}

fn google_client_secret(text: &str, id_position: usize) -> Option<String> {
    let window_start = id_position;
    let window_end = (id_position + 2_000).min(text.len());
    let window = &text[window_start..window_end];
    if let Some(base64_position) = window.find("Base64.getDecoder().decode(\"") {
        let rest = &window[base64_position + "Base64.getDecoder().decode(\"".len()..];
        if let Some(end) = rest.find('"') {
            let decoded =
                decode_base64(&rest[..end]).and_then(|bytes| String::from_utf8(bytes).ok())?;
            if decoded.starts_with("GOCSPX-") && valid_secret_text(&decoded) {
                return Some(decoded);
            }
        }
    }
    if let Some(secret) = token_with_prefix(window, "GOCSPX-", 20)
        && valid_secret_text(secret)
    {
        return Some(secret.to_string());
    }
    None
}

/// Extract `(client_id, client_secret, app_label)` for one route from the text
/// of an installed application source file.
pub fn extract_client(
    route: SubscriptionRoute,
    text: &str,
) -> Option<(String, Option<String>, &'static str)> {
    match route {
        SubscriptionRoute::OpenAiCodex => {
            if let Some(value) = assigned_quoted(text, "CODEX_OAUTH_CLIENT_ID")
                && valid_client_id_text(&value)
            {
                return Some((value, None, "hermes"));
            }
            let value = token_with_prefix(text, "app_", 16)?;
            if valid_client_id_text(value) {
                return Some((value.to_string(), None, "openai-codex-client"));
            }
            None
        }
        SubscriptionRoute::AnthropicClaudeCode => {
            if let Some(value) = assigned_quoted(text, "_OAUTH_CLIENT_ID")
                && valid_uuid_shape(&value)
            {
                return Some((value, None, "hermes"));
            }
            let value = quoted_after_key_within(text, "ANTHROPIC", "clientId", 800)?;
            if valid_uuid_shape(&value) {
                return Some((value, None, "anthropic-claude-code-client"));
            }
            None
        }
        SubscriptionRoute::GeminiAntigravity => {
            let client_id = google_client_id(text)?;
            let id_position = text.find(&client_id)?;
            let secret = google_client_secret(text, id_position);
            Some((client_id, secret, "gemini-antigravity-client"))
        }
    }
}

fn should_visit_directory(name: &str) -> bool {
    !matches!(
        name,
        "node_modules"
            | ".git"
            | "target"
            | "dist"
            | "vendor"
            | ".venv"
            | "venv"
            | "build"
            | ".gradle"
            | ".idea"
            | "out"
            | "__pycache__"
    )
}

fn is_source_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| SOURCE_FILE_NAMES.contains(&name))
}

/// Candidate application source files under the given roots (bounded breadth
/// first walk per root, so each root gets its own entry budget).
pub fn scan_source_files(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        if root.is_file() {
            if is_source_file(root) {
                out.push(root.clone());
            }
            continue;
        }
        if !root.is_dir() {
            continue;
        }
        let mut visited = 0usize;
        let mut queue: std::collections::VecDeque<(PathBuf, usize)> =
            std::collections::VecDeque::new();
        queue.push_back((root.clone(), 0));
        while let Some((dir, depth)) = queue.pop_front() {
            if depth > MAX_SCAN_DEPTH || visited >= MAX_VISITED_ENTRIES {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                visited += 1;
                if visited >= MAX_VISITED_ENTRIES {
                    break;
                }
                let path = entry.path();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_dir() {
                    let name = entry.file_name();
                    if should_visit_directory(&name.to_string_lossy()) {
                        queue.push_back((path, depth + 1));
                    }
                } else if file_type.is_file() && is_source_file(&path) {
                    out.push(path);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn read_source_text(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_SOURCE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Search the candidate source files for the route's public client config.
pub fn discover_client_from_paths(
    route: SubscriptionRoute,
    paths: &[PathBuf],
) -> Option<(ResolvedClient, PathBuf)> {
    for path in paths {
        let Some(text) = read_source_text(path) else {
            continue;
        };
        if let Some((client_id, client_secret, app)) = extract_client(route, &text) {
            return Some((
                ResolvedClient {
                    client_id,
                    client_secret,
                    source: format!("local:{} ({app})", path.display()),
                },
                path.clone(),
            ));
        }
    }
    None
}

/// Version of the local OAuth client configuration file
/// (`{"version":1,"clients":{"gemini":{"client_id":"...","client_secret":"***"}}}`).
pub const CLIENT_CONFIG_VERSION: u32 = 1;
/// Maximum bytes read from the local client configuration file.
const MAX_CLIENT_CONFIG_BYTES: u64 = 64 * 1024;

#[derive(Debug, Deserialize)]
struct LocalClientConfigFile {
    version: u32,
    clients: BTreeMap<String, LocalClientEntry>,
}

#[derive(Debug, Deserialize)]
struct LocalClientEntry {
    client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
}

/// Path of the optional local client config file outside the repository:
/// `IMPKEEPER_OAUTH_CLIENT_CONFIG` when set, else the first existing file
/// among `~/.config/impkeeper/oauth-clients.json`,
/// `~/.hermes/profiles/impkeeper/live-smoke/oauth-clients.json`, and their
/// pre-rename `synapbench` equivalents. The legacy paths are fallbacks only so
/// a previously installed client config keeps resolving after the rename; the
/// new-name paths always win.
pub fn default_client_config_path(
    home: &Path,
    env_lookup: impl FnOnce(&str) -> Option<String>,
) -> Option<PathBuf> {
    if let Some(value) = env_lookup("IMPKEEPER_OAUTH_CLIENT_CONFIG") {
        if !value.is_empty() {
            return Some(PathBuf::from(value));
        }
        return None;
    }
    let candidates = [
        home.join(".config")
            .join("impkeeper")
            .join("oauth-clients.json"),
        home.join(".hermes")
            .join("profiles")
            .join("impkeeper")
            .join("live-smoke")
            .join("oauth-clients.json"),
        home.join(".config")
            .join("synapbench")
            .join("oauth-clients.json"),
        home.join(".hermes")
            .join("profiles")
            .join("synapbench")
            .join("live-smoke")
            .join("oauth-clients.json"),
    ];
    candidates.into_iter().find(|path| path.exists())
}

/// Load the public OAuth client configuration of one route from a local client
/// config file outside the repository (mode 0600; the tracked tree is never
/// used for it). Returns `Ok(None)` when the file or the route entry is absent.
pub fn load_local_client_config(
    path: &Path,
    route: SubscriptionRoute,
) -> Result<Option<ResolvedClient>, &'static str> {
    if !path.exists() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path)
            .map_err(|_| "subscription_client_config_invalid")?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err("subscription_client_config_insecure");
        }
    }
    let metadata = fs::metadata(path).map_err(|_| "subscription_client_config_invalid")?;
    if metadata.len() > MAX_CLIENT_CONFIG_BYTES {
        return Err("subscription_client_config_invalid");
    }
    let bytes = fs::read(path).map_err(|_| "subscription_client_config_invalid")?;
    let parsed: LocalClientConfigFile =
        serde_json::from_slice(&bytes).map_err(|_| "subscription_client_config_invalid")?;
    if parsed.version != CLIENT_CONFIG_VERSION {
        return Err("subscription_client_config_invalid");
    }
    let Some(entry) = parsed.clients.get(route.provider()) else {
        return Ok(None);
    };
    if !valid_client_id_text(&entry.client_id) {
        return Err("subscription_client_config_invalid");
    }
    if let Some(secret) = entry.client_secret.as_deref()
        && !valid_secret_text(secret)
    {
        return Err("subscription_client_config_invalid");
    }
    Ok(Some(ResolvedClient {
        client_id: entry.client_id.clone(),
        client_secret: entry.client_secret.clone(),
        source: format!("local-config:{}", path.display()),
    }))
}

/// Fixed resolution chain for the public OAuth client configuration:
/// 1. non-empty value of the named environment variable (an explicitly empty
///    or malformed value is refused with `subscription_client_id_invalid`),
/// 2. the owner's local client config file outside the repository
///    (`subscription_client_config_insecure` / `subscription_client_config_invalid`
///    on a malformed file),
/// 3. local application sources (Hermes install directory plus configured
///    extra roots),
/// 4. embedded public route default (OpenAI and Anthropic only; the Gemini /
///    Antigravity route has no embedded default and fails with
///    `subscription_client_id_unavailable` when nothing is configured).
pub fn resolve_client(
    route: SubscriptionRoute,
    env_name: &str,
    env_lookup: impl FnOnce(&str) -> Option<String>,
    client_config: Option<&Path>,
    extra_roots: &[PathBuf],
    home: &Path,
) -> Result<ResolvedClient, &'static str> {
    if !valid_env_name(env_name) {
        return Err("subscription_client_id_invalid");
    }
    let config_entry = match client_config {
        Some(path) => load_local_client_config(path, route)?,
        None => None,
    };
    match env_lookup(env_name) {
        Some(value) if value.is_empty() || !valid_client_id_text(&value) => {
            Err("subscription_client_id_invalid")
        }
        Some(value) => Ok(ResolvedClient {
            client_id: value,
            client_secret: config_entry
                .and_then(|entry| entry.client_secret)
                .or_else(|| route.default_client_secret()),
            source: format!("env:{env_name}"),
        }),
        None => {
            if let Some(entry) = config_entry {
                return Ok(entry);
            }
            let mut roots = vec![home.join(".hermes").join("hermes-agent")];
            roots.extend(extra_roots.iter().cloned());
            let candidates = scan_source_files(&roots);
            if let Some((mut resolved, _path)) = discover_client_from_paths(route, &candidates) {
                if resolved.client_secret.is_none() {
                    resolved.client_secret = route.default_client_secret();
                }
                return Ok(resolved);
            }
            match route.default_client_id() {
                Some(client_id) => Ok(ResolvedClient {
                    client_id: client_id.to_string(),
                    client_secret: route.default_client_secret(),
                    source: "builtin".to_string(),
                }),
                None => Err("subscription_client_id_unavailable"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canary_secret() -> String {
        format!("{}{}", "GOCS", "PX-CANARYsecretCANARYsecretCANARY12")
    }

    /// Synthetic Google-style public client id for fixtures (the real
    /// Antigravity client configuration lives only in the owner's local client
    /// config file outside the repository).
    fn synthetic_google_client_id(label: &str) -> String {
        format!(
            "{}{}{}",
            "1071006060591-", label, ".apps.googleusercontent.com"
        )
    }

    fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(&path, content).expect("write");
        path
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
    }

    #[test]
    fn extracts_clients_from_hermes_and_tokenapp_sources() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gemini_id = synthetic_google_client_id("fixtureclient1234567890");
        let hermes_consts = write(
            dir.path(),
            "hermes_cli/auth_constants.py",
            "CODEX_OAUTH_CLIENT_ID = \"app_EMoamEEZ73f0CkXaXp7hrann\"\n",
        );
        let hermes_anthropic = write(
            dir.path(),
            "agent/anthropic_credentials.py",
            "_OAUTH_CLIENT_ID = \"9d1c250a-e61b-44d9-88ed-5944d1962f5e\"\n",
        );
        let secret_b64 = crate::subscription::base64url_encode(canary_secret().as_bytes());
        let tokenapp = write(
            dir.path(),
            "oauth/OAuthProvider.kt",
            &format!(
                "val OPENAI = OAuthProviderConfig(clientId = \"app_EMoamEEZ73f0CkXaXp7hrann\")\nval ANTHROPIC = OAuthProviderConfig(clientId = \"9d1c250a-e61b-44d9-88ed-5944d1965f2e\")\nval GEMINI = OAuthProviderConfig(\n  clientId = \"{gemini_id}\",\n  clientSecret = String(Base64.getDecoder().decode(\"{secret_b64}\"), Charsets.UTF_8),\n)\n"
            ),
        );

        let files = scan_source_files(&[dir.path().to_path_buf()]);
        assert!(files.contains(&hermes_consts));
        assert!(files.contains(&hermes_anthropic));
        assert!(files.contains(&tokenapp));

        let openai = extract_client(
            SubscriptionRoute::OpenAiCodex,
            &fs::read_to_string(&hermes_consts).unwrap(),
        )
        .expect("openai");
        assert_eq!(openai.0, "app_EMoamEEZ73f0CkXaXp7hrann");
        assert_eq!(openai.1, None);
        assert_eq!(openai.2, "hermes");

        let anthropic = extract_client(
            SubscriptionRoute::AnthropicClaudeCode,
            &fs::read_to_string(&hermes_anthropic).unwrap(),
        )
        .expect("anthropic");
        assert_eq!(anthropic.0, "9d1c250a-e61b-44d9-88ed-5944d1962f5e");

        let gemini_text = fs::read_to_string(&tokenapp).unwrap();
        let gemini =
            extract_client(SubscriptionRoute::GeminiAntigravity, &gemini_text).expect("gemini");
        assert_eq!(gemini.0, gemini_id);
        let canary = canary_secret();
        assert_eq!(gemini.1.as_deref(), Some(canary.as_str()));
    }

    #[test]
    fn resolution_chain_prefers_env_then_local_then_builtin() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");
        let hermes = home.join(".hermes").join("hermes-agent");
        write(
            &hermes,
            "hermes_cli/auth_constants.py",
            "CODEX_OAUTH_CLIENT_ID = \"app_LOCALdiscovered1234567890\"\n",
        );
        let route = SubscriptionRoute::OpenAiCodex;

        let env = resolve_client(
            route,
            "IMPKEEPER_CLIENT_ID",
            |name| (name == "IMPKEEPER_CLIENT_ID").then(|| "app_ENVoverride1234567890".to_string()),
            None,
            &[],
            &home,
        )
        .expect("env");
        assert_eq!(env.client_id, "app_ENVoverride1234567890");
        assert!(env.source.starts_with("env:"));

        let local = resolve_client(route, "IMPKEEPER_CLIENT_ID", |_| None, None, &[], &home)
            .expect("local");
        assert_eq!(local.client_id, "app_LOCALdiscovered1234567890");
        assert!(local.source.starts_with("local:"));
        assert!(local.source.contains("hermes"));

        let empty_home = dir.path().join("empty-home");
        let builtin = resolve_client(
            route,
            "IMPKEEPER_CLIENT_ID",
            |_| None,
            None,
            &[],
            &empty_home,
        )
        .expect("builtin");
        assert_eq!(builtin.client_id, "app_EMoamEEZ73f0CkXaXp7hrann");
        assert_eq!(builtin.source, "builtin");

        assert_eq!(
            resolve_client(
                route,
                "IMPKEEPER_CLIENT_ID",
                |_| Some(String::new()),
                None,
                &[],
                &home
            ),
            Err("subscription_client_id_invalid")
        );
        assert_eq!(
            resolve_client(route, "bad name", |_| None, None, &[], &home),
            Err("subscription_client_id_invalid")
        );

        // Extra roots (for example a TokenApp checkout) are scanned too and
        // carry the public Google client secret as base64 in the same block.
        let gemini_id = synthetic_google_client_id("fixtureclient1234567890");
        let secret_b64 = crate::subscription::base64url_encode(canary_secret().as_bytes());
        let app_root = dir.path().join("TokenAppMobile");
        write(
            &app_root,
            "app/src/main/java/com/tokenapp/mobile/oauth/OAuthProvider.kt",
            &format!(
                "val GEMINI = OAuthProviderConfig(\n  clientId = \"{gemini_id}\",\n  clientSecret = String(Base64.getDecoder().decode(\"{secret_b64}\"), Charsets.UTF_8),\n)\n"
            ),
        );
        let gemini = resolve_client(
            SubscriptionRoute::GeminiAntigravity,
            "IMPKEEPER_CLIENT_ID",
            |_| None,
            None,
            &[app_root],
            &empty_home,
        )
        .expect("gemini local");
        assert_eq!(gemini.client_id, gemini_id);
        let canary = canary_secret();
        assert_eq!(gemini.client_secret.as_deref(), Some(canary.as_str()));
        assert!(gemini.source.starts_with("local:"));
    }

    #[test]
    fn gemini_route_has_no_embedded_client_config_and_fails_closed() {
        let route = SubscriptionRoute::GeminiAntigravity;
        assert_eq!(route.provider(), "gemini");
        assert_eq!(route.default_client_id(), None);
        assert_eq!(route.default_client_secret(), None);
        assert_eq!(route.scopes().len(), 5);
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            resolve_client(
                route,
                "IMPKEEPER_CLIENT_ID",
                |_| None,
                None,
                &[],
                &dir.path().join("empty-home")
            ),
            Err("subscription_client_id_unavailable")
        );
    }

    #[test]
    fn local_client_config_resolves_google_route_and_requires_private_mode() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gemini_id = synthetic_google_client_id("fixtureconfig1234567890");
        let secret = canary_secret();
        let config = write(
            dir.path(),
            "oauth-clients.json",
            &format!(
                "{{\"version\":1,\"clients\":{{\"gemini\":{{\"client_id\":\"{gemini_id}\",\"client_secret\":\"{secret}\"}}}}}}"
            ),
        );
        #[cfg(unix)]
        set_mode(&config, 0o600);
        let empty_home = dir.path().join("empty-home");

        let resolved = resolve_client(
            SubscriptionRoute::GeminiAntigravity,
            "IMPKEEPER_CLIENT_ID",
            |_| None,
            Some(&config),
            &[],
            &empty_home,
        )
        .expect("local config");
        assert_eq!(resolved.client_id, gemini_id);
        assert_eq!(resolved.client_secret.as_deref(), Some(secret.as_str()));
        assert!(resolved.source.starts_with("local-config:"));

        // A non-empty env override replaces the client id but keeps the
        // configured secret.
        let overridden = resolve_client(
            SubscriptionRoute::GeminiAntigravity,
            "IMPKEEPER_CLIENT_ID",
            |_| Some("override-client".to_string()),
            Some(&config),
            &[],
            &empty_home,
        )
        .expect("env override");
        assert_eq!(overridden.client_id, "override-client");
        assert_eq!(overridden.client_secret.as_deref(), Some(secret.as_str()));
        assert_eq!(overridden.source, "env:IMPKEEPER_CLIENT_ID");

        #[cfg(unix)]
        {
            set_mode(&config, 0o644);
            assert_eq!(
                resolve_client(
                    SubscriptionRoute::GeminiAntigravity,
                    "IMPKEEPER_CLIENT_ID",
                    |_| None,
                    Some(&config),
                    &[],
                    &empty_home
                ),
                Err("subscription_client_config_insecure")
            );
            set_mode(&config, 0o600);
        }

        fs::write(&config, "{\"version\":2,\"clients\":{}}").expect("write");
        assert_eq!(
            resolve_client(
                SubscriptionRoute::GeminiAntigravity,
                "IMPKEEPER_CLIENT_ID",
                |_| None,
                Some(&config),
                &[],
                &empty_home
            ),
            Err("subscription_client_config_invalid")
        );
    }

    #[test]
    fn default_client_config_path_prefers_env_and_finds_profile_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");
        let env_path = dir.path().join("custom.json");
        assert_eq!(
            default_client_config_path(&home, |name| {
                (name == "IMPKEEPER_OAUTH_CLIENT_CONFIG").then(|| env_path.display().to_string())
            }),
            Some(env_path)
        );
        assert_eq!(
            default_client_config_path(&home, |name| {
                (name == "IMPKEEPER_OAUTH_CLIENT_CONFIG").then(String::new)
            }),
            None
        );
        assert_eq!(default_client_config_path(&home, |_| None), None);

        let profile_file = write(
            &home,
            ".hermes/profiles/impkeeper/live-smoke/oauth-clients.json",
            "{}",
        );
        assert_eq!(
            default_client_config_path(&home, |_| None),
            Some(profile_file)
        );
        let config_file = write(&home, ".config/impkeeper/oauth-clients.json", "{}");
        assert_eq!(
            default_client_config_path(&home, |_| None),
            Some(config_file)
        );
    }

    #[test]
    fn default_client_config_path_falls_back_to_legacy_synapbench_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");

        // With no new-name path present, the legacy profile path resolves.
        let legacy_profile = write(
            &home,
            ".hermes/profiles/synapbench/live-smoke/oauth-clients.json",
            "{}",
        );
        assert_eq!(
            default_client_config_path(&home, |_| None),
            Some(legacy_profile)
        );

        // The legacy `.config` path precedes the legacy profile path.
        let legacy_config = write(&home, ".config/synapbench/oauth-clients.json", "{}");
        assert_eq!(
            default_client_config_path(&home, |_| None),
            Some(legacy_config)
        );

        // Even the lower-ranked new-name profile path beats the legacy config.
        let profile_file = write(
            &home,
            ".hermes/profiles/impkeeper/live-smoke/oauth-clients.json",
            "{}",
        );
        assert_eq!(
            default_client_config_path(&home, |_| None),
            Some(profile_file)
        );

        // A new-name path always wins over any legacy fallback.
        let config_file = write(&home, ".config/impkeeper/oauth-clients.json", "{}");
        assert_eq!(
            default_client_config_path(&home, |_| None),
            Some(config_file)
        );
    }
}
