// Standalone evidence probe; see the WP09 closure readiness review for invocation.
use synapbench_extensions::{content_sha256, parse_skill_md};

fn main() {
    let input = std::fs::read_to_string(std::env::args_os().nth(1).expect("SKILL.md path"))
        .expect("read UTF-8 sample");
    assert_eq!(
        content_sha256(input.as_bytes()),
        "1120b3769e2985cefb3d25be981b1f914abeba57ae079b83c20c666c164fa9fe"
    );
    let (meta, body) = parse_skill_md(&input).expect("parse pinned original");
    let (header, expected_body) = input.split_once("\n---\n").expect("closing fence");
    assert_eq!(meta.name, "brand-guidelines");
    assert_eq!(
        Some(meta.description.as_str()),
        header
            .lines()
            .find_map(|line| line.strip_prefix("description: "))
    );
    assert_eq!(
        meta.license.as_deref(),
        Some("Complete terms in LICENSE.txt")
    );
    assert!(meta.version.is_none() && meta.tags.is_empty());
    assert!(!body.is_empty());
    assert_eq!(body.as_bytes(), expected_body.as_bytes());
    let modified = input.replacen("---\n", "---\nunsupported: yes\n", 1);
    assert_eq!(
        parse_skill_md(&modified).unwrap_err().label(),
        "extension_frontmatter_key"
    );
    println!(
        "original: metadata matched; {} body bytes preserved; modified control: unknown key rejected",
        body.len()
    );
}
