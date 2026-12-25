//! Strict `SKILL.md` frontmatter subset parser.
//!
//! Accepted shape: the first line is exactly `---`, followed by
//! `key: value` scalar lines and `key:` lines followed by `- item` list lines,
//! closed by a line that is exactly `---`. Everything else (comments, blank
//! lines, indentation, quoting, flow collections, block scalars, anchors,
//! tags, multi-line values, tabs, carriage returns, unknown or duplicate keys)
//! is rejected with a fixed label. The markdown body after the closing fence
//! is data: it is never parsed, interpreted or executed.

use crate::{ExtensionError, rule};

pub const MAX_FRONTMATTER_BYTES: usize = 4 * 1024;
pub const MAX_FRONTMATTER_LINES: usize = 64;
const MAX_KEY_CHARS: usize = 32;
const MAX_VALUE_BYTES: usize = 512;
const MAX_LIST_ITEMS: usize = 16;

/// Keys accepted in the frontmatter subset (`tags` is the only list key).
pub const FRONTMATTER_ALLOWED_KEYS: [&str; 5] =
    ["name", "description", "version", "license", "tags"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFrontmatter {
    pub name: String,
    pub description: String,
    pub version: Option<String>,
    pub license: Option<String>,
    pub tags: Vec<String>,
}

/// Structural split only: returns the frontmatter region (without fences) and
/// the body after the closing fence. Performs no scalar validation.
pub fn split_skill_md(text: &str) -> Result<(&str, &str), ExtensionError> {
    let rest = text
        .strip_prefix("---\n")
        .ok_or_else(|| rule("extension_frontmatter_missing"))?;
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        let stripped = line.strip_suffix('\n').unwrap_or(line);
        if stripped == "---" {
            let front = &rest[..offset];
            let body = &rest[offset + line.len()..];
            return Ok((front, body));
        }
        offset += line.len();
    }
    Err(rule("extension_frontmatter_unterminated"))
}

fn is_key(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_KEY_CHARS
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

fn check_scalar(value: &str) -> Result<(), ExtensionError> {
    let first = value.chars().next();
    let bad_start = matches!(
        first,
        Some(
            '"' | '\''
                | '|'
                | '>'
                | '&'
                | '*'
                | '!'
                | '%'
                | '@'
                | '`'
                | '#'
                | '{'
                | '}'
                | '['
                | ']'
                | ','
                | '?'
                | '-'
        )
    );
    if value.is_empty()
        || value.len() > MAX_VALUE_BYTES
        || bad_start
        || value.trim() != value
        || value.contains(": ")
        || value.contains(" #")
        || value.ends_with(':')
    {
        return Err(rule("extension_frontmatter_value"));
    }
    Ok(())
}

/// Parses the frontmatter region (the text between the fences).
pub fn parse_frontmatter(region: &str) -> Result<SkillFrontmatter, ExtensionError> {
    if region.len() > MAX_FRONTMATTER_BYTES {
        return Err(rule("extension_frontmatter_size"));
    }
    if region.is_empty() {
        return Err(rule("extension_frontmatter_required"));
    }
    if region.chars().any(|c| c.is_control() && c != '\n') {
        return Err(rule("extension_frontmatter_syntax"));
    }
    let lines: Vec<&str> = region
        .strip_suffix('\n')
        .unwrap_or(region)
        .split('\n')
        .collect();
    if lines.len() > MAX_FRONTMATTER_LINES {
        return Err(rule("extension_frontmatter_size"));
    }

    let mut scalars: Vec<(String, String)> = Vec::new();
    let mut lists: Vec<(String, Vec<String>)> = Vec::new();
    // Key of the list currently being filled (declared with an empty value).
    let mut open_list: Option<String> = None;

    for line in lines {
        if let Some(item) = line.strip_prefix("- ") {
            let Some(key) = open_list.as_ref() else {
                return Err(rule("extension_frontmatter_syntax"));
            };
            check_scalar(item)?;
            let Some((_, items)) = lists.iter_mut().find(|(name, _)| name == key) else {
                return Err(rule("extension_frontmatter_syntax"));
            };
            if items.len() >= MAX_LIST_ITEMS {
                return Err(rule("extension_frontmatter_size"));
            }
            items.push(item.to_string());
            continue;
        }
        let (key, value) = match line.split_once(": ") {
            Some((key, value)) => (key, Some(value)),
            None => match line.strip_suffix(':') {
                Some(key) => (key, None),
                None => return Err(rule("extension_frontmatter_syntax")),
            },
        };
        if !is_key(key) {
            return Err(rule("extension_frontmatter_syntax"));
        }
        if !FRONTMATTER_ALLOWED_KEYS.contains(&key) {
            return Err(rule("extension_frontmatter_key"));
        }
        if scalars.iter().any(|(name, _)| name == key) || lists.iter().any(|(name, _)| name == key)
        {
            return Err(rule("extension_frontmatter_duplicate"));
        }
        let is_list_key = key == "tags";
        match (value, is_list_key) {
            (Some(value), false) => {
                check_scalar(value)?;
                scalars.push((key.to_string(), value.to_string()));
                open_list = None;
            }
            (None, true) => {
                lists.push((key.to_string(), Vec::new()));
                open_list = Some(key.to_string());
            }
            _ => return Err(rule("extension_frontmatter_value")),
        }
    }
    if lists.iter().any(|(_, items)| items.is_empty()) {
        return Err(rule("extension_frontmatter_value"));
    }
    let take = |key: &str| {
        scalars
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    };
    let (Some(name), Some(description)) = (take("name"), take("description")) else {
        return Err(rule("extension_frontmatter_required"));
    };
    let tags = lists
        .into_iter()
        .find(|(name, _)| name == "tags")
        .map(|(_, items)| items)
        .unwrap_or_default();
    Ok(SkillFrontmatter {
        name,
        description,
        version: take("version"),
        license: take("license"),
        tags,
    })
}

/// Splits and strictly parses a full `SKILL.md`, returning the frontmatter and
/// the body text after the closing fence.
pub fn parse_skill_md(text: &str) -> Result<(SkillFrontmatter, &str), ExtensionError> {
    let (region, body) = split_skill_md(text)?;
    let frontmatter = parse_frontmatter(region)?;
    Ok((frontmatter, body))
}
