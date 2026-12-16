use std::fs;
use std::path::{Path, PathBuf};

fn collect_markdown(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if matches!(
                name.as_ref(),
                ".git" | "target" | "node_modules" | "spikes" | "crates"
            ) {
                continue;
            }
            collect_markdown(&path, files);
        } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
            files.push(path);
        }
    }
}

fn relative_links(text: &str) -> Vec<String> {
    let mut links = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut in_fence = false;
    while i < bytes.len() {
        // Skip fenced code blocks line-by-line.
        if bytes[i] == b'\n' {
            let rest = &text[i + 1..];
            if rest.starts_with("```") {
                in_fence = !in_fence;
            }
            i += 1;
            continue;
        }
        if !in_fence && bytes[i] == b']' && i + 1 < bytes.len() && bytes[i + 1] == b'(' {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] != b')' && bytes[j] != b'\n' {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b')' {
                let raw = text[i + 2..j].trim();
                let target = raw
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches(|c| c == '<' || c == '>');
                if !target.is_empty()
                    && !target.starts_with("http://")
                    && !target.starts_with("https://")
                    && !target.starts_with("mailto:")
                    && !target.starts_with('#')
                {
                    let without_anchor = target.split('#').next().unwrap_or(target);
                    if !without_anchor.is_empty() {
                        links.push(without_anchor.to_string());
                    }
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    links
}

#[test]
fn relative_markdown_links_resolve() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root");
    let mut files = Vec::new();
    for name in ["README.md", "AGENTS.md", "GLOSSARY.md", "CONTRIBUTING.md"] {
        let path = root.join(name);
        if path.exists() {
            files.push(path);
        }
    }
    collect_markdown(&root.join("docs"), &mut files);
    assert!(!files.is_empty(), "no markdown files found");

    let mut checked = 0usize;
    let mut missing = Vec::new();
    for file in &files {
        let text = fs::read_to_string(file).expect("read markdown");
        for link in relative_links(&text) {
            checked += 1;
            let target = file.parent().expect("parent").join(&link);
            let normalized = normalize(&target);
            if !normalized.exists() {
                missing.push(format!(
                    "{} -> {}",
                    file.strip_prefix(root).unwrap_or(file).display(),
                    link
                ));
            }
        }
    }
    assert!(
        checked > 100,
        "expected >100 relative links, checked {checked}"
    );
    assert!(missing.is_empty(), "missing links: {missing:#?}");
}

fn normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                result.pop();
            }
            std::path::Component::CurDir => {}
            other => result.push(other.as_os_str()),
        }
    }
    result
}
