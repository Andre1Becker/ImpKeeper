use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use synapbench_extensions::{
    ActivationState, Availability, CatalogCandidate, CatalogFilter, CatalogMetadata, ExtensionType,
    FILE_KIND_ORDER, FileEntry, FileKind, InstallScope, InstallState, MAX_BODY_BYTES,
    MAX_MANIFEST_BYTES, PackageSnapshot, PermissionKind, SCOPE_KIND_ORDER, ScopeContext, ScopeKind,
    ScopeRef, ScopeRule, SemVer, canonical_json, check_activation_allowed,
    compute_integrity_digest, compute_permission_digest, estimate_tokens, filter_catalog,
    parse_frontmatter, parse_manifest, parse_manifest_value, parse_package_snapshot,
    parse_skill_md, project_exposure, resolve_availability, split_skill_md,
    validate_activation_scope, validate_package,
};

const SKILL_MD: &str = "---\nname: alpha-review\ndescription: Review rust changes\nversion: 1.2.3\ntags:\n- review\n- rust\n---\n# Alpha review\n\nRead the diff carefully.\n";

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn manifest_value() -> Value {
    json!({
        "schema_version": 1,
        "id": "alpha-review",
        "type": "skill",
        "version": "1.2.3",
        "name": "Alpha review",
        "description": "Review rust changes",
        "license": "Apache-2.0",
        "origin": "local_directory",
        "compatibility": {"min_extension_contract": 1, "platforms": ["any"]},
        "dependencies": [],
        "entry_points": [
            {"kind": "instructions", "path": "SKILL.md"},
            {"kind": "script", "path": "scripts/run.sh"}
        ],
        "tools": ["diff-reader"],
        "permissions": [
            {"kind": "file_read", "target": "src/**"},
            {"kind": "network", "target": "api.example.test:443"}
        ],
        "credentials": ["EXAMPLE_API"],
        "resource_limits": {
            "max_context_tokens": 2000,
            "max_runtime_seconds": 0,
            "max_memory_mb": 0
        },
        "config_keys": ["review_depth"],
        "persistence": "none",
        "activation": {"languages": ["rust"], "phases": ["review"], "roles": []}
    })
}

fn files() -> Vec<FileEntry> {
    vec![
        FileEntry {
            path: "scripts/run.sh".to_string(),
            size: 12,
            sha256: sha(b"echo hello\n\n"),
            kind: FileKind::Script,
        },
        FileEntry {
            path: "SKILL.md".to_string(),
            size: SKILL_MD.len() as u64,
            sha256: sha(SKILL_MD.as_bytes()),
            kind: FileKind::Instructions,
        },
    ]
}

fn snapshot() -> PackageSnapshot {
    let manifest = parse_manifest_value(&manifest_value()).expect("manifest");
    let files = files();
    let digest = compute_integrity_digest(&manifest, &files);
    PackageSnapshot {
        manifest,
        files,
        skill_md: SKILL_MD.to_string(),
        integrity_digest: digest,
    }
}

fn manifest_label(mutate: impl FnOnce(&mut Value)) -> &'static str {
    let mut value = manifest_value();
    mutate(&mut value);
    parse_manifest_value(&value)
        .expect_err("manifest refused")
        .label()
}

fn package_label(mutate: impl FnOnce(&mut PackageSnapshot)) -> &'static str {
    let mut snapshot = snapshot();
    mutate(&mut snapshot);
    validate_package(&snapshot)
        .expect_err("package refused")
        .label()
}

fn redigest(snapshot: &mut PackageSnapshot) {
    snapshot.integrity_digest = compute_integrity_digest(&snapshot.manifest, &snapshot.files);
}

// ---------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------

#[test]
fn valid_manifest_parses_and_round_trips_canonically() {
    let manifest = parse_manifest_value(&manifest_value()).unwrap();
    assert_eq!(manifest.id, "alpha-review");
    assert_eq!(manifest.extension_type, ExtensionType::Skill);
    assert_eq!(manifest.version.to_string(), "1.2.3");
    assert_eq!(manifest.permissions.len(), 2);
    // Canonical form is stable regardless of authored key order.
    let reparsed = parse_manifest(&canonical_json(&manifest.to_value())).unwrap();
    assert_eq!(reparsed, manifest);
    assert_eq!(reparsed.canonical_json(), manifest.canonical_json());
    let text = serde_json::to_string(&manifest_value()).unwrap();
    assert_eq!(parse_manifest(&text).unwrap(), manifest);
}

#[test]
fn all_fifteen_types_validate_and_only_skill_is_activatable() {
    let labels = [
        "skill",
        "tool",
        "plugin",
        "mcp_server",
        "hook",
        "agent_template",
        "workflow_template",
        "provider_adapter",
        "context_processor",
        "output_filter",
        "knowledge_connector",
        "notification_connector",
        "evaluator",
        "ui_extension",
        "theme",
    ];
    assert_eq!(
        synapbench_extensions::EXTENSION_TYPE_ORDER.len(),
        labels.len()
    );
    for (kind, label) in synapbench_extensions::EXTENSION_TYPE_ORDER
        .iter()
        .zip(labels)
    {
        assert_eq!(kind.as_str(), label);
        assert_eq!(ExtensionType::from_label(label), Some(*kind));
        assert_eq!(kind.is_activatable(), label == "skill");
        if label == "skill" {
            continue;
        }
        let mut value = manifest_value();
        value["type"] = json!(label);
        let (kind, path) = match label {
            "hook" => ("hook", "hook.json"),
            "agent_template" => ("template", "agent-template.json"),
            "workflow_template" => ("workflow", "workflow.json"),
            _ => ("module", "module.wasm"),
        };
        value["entry_points"] = json!([{"kind": kind, "path": path}]);
        parse_manifest_value(&value).unwrap_or_else(|error| panic!("{label}: {error}"));
    }
    assert_eq!(ExtensionType::from_label("Skill"), None);
    assert_eq!(ExtensionType::from_label("unknown"), None);
}

#[test]
fn manifest_validation_labels_follow_the_documented_order() {
    // Syntax and size.
    assert_eq!(
        parse_manifest("not json").unwrap_err().label(),
        "extension_manifest_parse"
    );
    assert_eq!(
        parse_manifest("[]").unwrap_err().label(),
        "extension_manifest_parse"
    );
    let huge = format!("{{\"padding\":\"{}\"}}", "x".repeat(MAX_MANIFEST_BYTES));
    assert_eq!(
        parse_manifest(&huge).unwrap_err().label(),
        "extension_manifest_size"
    );
    // Keys.
    assert_eq!(
        manifest_label(|v| {
            v["surprise"] = json!(1);
        }),
        "extension_manifest_unknown_key"
    );
    assert_eq!(
        manifest_label(|v| {
            v.as_object_mut().unwrap().remove("license");
        }),
        "extension_manifest_missing_key"
    );
    assert_eq!(
        manifest_label(|v| {
            v["compatibility"]["extra"] = json!(true);
        }),
        "extension_manifest_unknown_key"
    );
    assert_eq!(
        manifest_label(|v| {
            v["permissions"][0]["extra"] = json!(true);
        }),
        "extension_manifest_unknown_key"
    );
    assert_eq!(
        manifest_label(|v| {
            v["resource_limits"]
                .as_object_mut()
                .unwrap()
                .remove("max_memory_mb");
        }),
        "extension_manifest_missing_key"
    );
    assert_eq!(
        manifest_label(|v| {
            v["activation"]["extra"] = json!([]);
        }),
        "extension_manifest_unknown_key"
    );
    // Unknown keys win over later semantic errors.
    assert_eq!(
        manifest_label(|v| {
            v["surprise"] = json!(1);
            v["id"] = json!("BAD ID");
        }),
        "extension_manifest_unknown_key"
    );
    // Typed decode.
    assert_eq!(
        manifest_label(|v| {
            v["schema_version"] = json!("1");
        }),
        "extension_manifest_field"
    );
    assert_eq!(
        manifest_label(|v| {
            v["tools"] = json!("diff-reader");
        }),
        "extension_manifest_field"
    );
    // Semantic checks in order.
    assert_eq!(
        manifest_label(|v| {
            v["schema_version"] = json!(2);
            v["id"] = json!("BAD ID");
        }),
        "extension_schema_version"
    );
    assert_eq!(
        manifest_label(|v| {
            v["id"] = json!("Bad_ID");
            v["type"] = json!("nope");
        }),
        "extension_id"
    );
    assert_eq!(
        manifest_label(|v| {
            v["type"] = json!("nope");
            v["version"] = json!("x");
        }),
        "extension_type"
    );
    assert_eq!(
        manifest_label(|v| {
            v["version"] = json!("01.2.3");
            v["name"] = json!("");
        }),
        "extension_version"
    );
    assert_eq!(
        manifest_label(|v| {
            v["name"] = json!("");
            v["origin"] = json!("registry");
        }),
        "extension_text"
    );
    assert_eq!(
        manifest_label(|v| {
            v["origin"] = json!("git");
            v["compatibility"]["platforms"] = json!([]);
        }),
        "extension_origin"
    );
    assert_eq!(
        manifest_label(|v| {
            v["compatibility"]["platforms"] = json!([]);
            v["dependencies"] = json!([{"id": "alpha-review", "version": "1.0.0"}]);
        }),
        "extension_compatibility"
    );
    assert_eq!(
        manifest_label(|v| {
            v["compatibility"]["min_extension_contract"] = json!(7);
        }),
        "extension_incompatible"
    );
    assert_eq!(
        manifest_label(|v| {
            v["dependencies"] = json!([{"id": "alpha-review", "version": "1.0.0"}]);
            v["entry_points"] = json!([]);
        }),
        "extension_dependency"
    );
    assert_eq!(
        manifest_label(|v| {
            v["entry_points"] = json!([]);
            v["tools"] = json!(["bad tool"]);
        }),
        "extension_entry_point"
    );
    assert_eq!(
        manifest_label(|v| {
            v["tools"] = json!(["bad tool"]);
            v["permissions"] = json!([{"kind": "root", "target": "x"}]);
        }),
        "extension_tool"
    );
    assert_eq!(
        manifest_label(|v| {
            v["permissions"] = json!([{"kind": "root", "target": "x"}]);
            v["credentials"] = json!(["bad name"]);
        }),
        "extension_permission_kind"
    );
    assert_eq!(
        manifest_label(|v| {
            v["credentials"] = json!(["bad name"]);
            v["resource_limits"]["max_context_tokens"] = json!(0);
        }),
        "extension_credential"
    );
    assert_eq!(
        manifest_label(|v| {
            v["resource_limits"]["max_context_tokens"] = json!(0);
            v["config_keys"] = json!(["a b"]);
        }),
        "extension_resource_limit"
    );
    assert_eq!(
        manifest_label(|v| {
            v["config_keys"] = json!(["a b"]);
            v["persistence"] = json!("forever");
        }),
        "extension_config_key"
    );
    assert_eq!(
        manifest_label(|v| {
            v["persistence"] = json!("forever");
            v["activation"]["languages"] = json!(["bad lang"]);
        }),
        "extension_persistence"
    );
    assert_eq!(
        manifest_label(|v| {
            v["activation"]["roles"] = json!(["a", "a"]);
        }),
        "extension_activation_filter"
    );
}

#[test]
fn manifest_field_bounds_and_shapes_are_enforced() {
    assert_eq!(
        manifest_label(|v| v["name"] = json!("x".repeat(81))),
        "extension_text"
    );
    assert_eq!(
        manifest_label(|v| v["description"] = json!("line\nbreak")),
        "extension_text"
    );
    assert_eq!(
        manifest_label(|v| v["description"] = json!("x".repeat(513))),
        "extension_text"
    );
    assert_eq!(
        manifest_label(|v| v["license"] = json!("not a license")),
        "extension_text"
    );
    assert_eq!(
        manifest_label(|v| v["id"] = json!("a".repeat(65))),
        "extension_id"
    );
    assert_eq!(manifest_label(|v| v["id"] = json!("")), "extension_id");
    assert_eq!(
        manifest_label(|v| v["compatibility"]["platforms"] = json!(["any", "any"])),
        "extension_compatibility"
    );
    assert_eq!(
        manifest_label(|v| v["compatibility"]["platforms"] = json!(["plan9"])),
        "extension_compatibility"
    );
    assert_eq!(
        manifest_label(|v| v["compatibility"]["min_extension_contract"] = json!(0)),
        "extension_compatibility"
    );
    let too_many_tools: Vec<String> = (0..33).map(|i| format!("tool{i}")).collect();
    assert_eq!(
        manifest_label(|v| v["tools"] = json!(too_many_tools)),
        "extension_tool"
    );
    assert_eq!(
        manifest_label(|v| v["tools"] = json!(["dup", "dup"])),
        "extension_tool"
    );
    let too_many_permissions: Vec<Value> = (0..33)
        .map(|i| json!({"kind": "file_read", "target": format!("dir{i}/**")}))
        .collect();
    assert_eq!(
        manifest_label(|v| v["permissions"] = json!(too_many_permissions)),
        "extension_permission_limit"
    );
    assert_eq!(
        manifest_label(|v| v["permissions"] =
            json!([{"kind": "shell", "target": "ls"}, {"kind": "shell", "target": "ls"}])),
        "extension_permission_duplicate"
    );
    for bad_target in ["", "has space", "semi;colon", "quote\"", &"t".repeat(257)] {
        assert_eq!(
            manifest_label(|v| v["permissions"] = json!([{"kind": "env", "target": bad_target}])),
            "extension_permission_target",
            "{bad_target:?}"
        );
    }
    assert_eq!(
        manifest_label(|v| v["resource_limits"]["max_runtime_seconds"] = json!(3601)),
        "extension_resource_limit"
    );
    assert_eq!(
        manifest_label(|v| v["resource_limits"]["max_memory_mb"] = json!(-1)),
        "extension_manifest_field"
    );
    // Skill entry points must be exactly SKILL.md instructions plus scripts.
    assert_eq!(
        manifest_label(
            |v| v["entry_points"] = json!([{"kind": "instructions", "path": "other.md"}])
        ),
        "extension_entry_point"
    );
    assert_eq!(
        manifest_label(|v| v["entry_points"] = json!([
            {"kind": "instructions", "path": "SKILL.md"},
            {"kind": "executable", "path": "bin/run"}
        ])),
        "extension_entry_point"
    );
    assert_eq!(
        manifest_label(|v| v["entry_points"] = json!([
            {"kind": "instructions", "path": "SKILL.md"},
            {"kind": "script", "path": "../escape.sh"}
        ])),
        "extension_entry_point"
    );
    assert_eq!(
        manifest_label(|v| {
            v["type"] = json!("tool");
            v["entry_points"] = json!([]);
        }),
        "extension_entry_point"
    );
    for kind in [
        "file_read",
        "file_write",
        "network",
        "credential",
        "shell",
        "process",
        "mcp",
        "browser",
        "env",
    ] {
        assert_eq!(PermissionKind::from_label(kind).unwrap().as_str(), kind);
    }
    assert_eq!(PermissionKind::from_label("File_Read"), None);
}

#[test]
fn semantic_versions_follow_the_strict_grammar() {
    for ok in ["0.0.0", "1.2.3", "10.20.30", "999999999.0.1"] {
        assert_eq!(SemVer::parse(ok).unwrap().to_string(), ok);
    }
    for bad in [
        "",
        "1",
        "1.2",
        "1.2.3.4",
        "01.2.3",
        "1.02.3",
        "1.2.03",
        "1.2.3-rc1",
        "1.2.3+build",
        "+1.2.3",
        "v1.2.3",
        "1..3",
        "1.2.-3",
        " 1.2.3",
        "1.2.3 ",
        "1000000000.0.0",
        "1.2.x",
    ] {
        assert_eq!(
            SemVer::parse(bad).unwrap_err().label(),
            "extension_version",
            "{bad:?}"
        );
    }
    assert!(SemVer::parse("1.10.0").unwrap() > SemVer::parse("1.9.9").unwrap());
}

// ---------------------------------------------------------------------------
// Frontmatter
// ---------------------------------------------------------------------------

fn front_label(text: &str) -> &'static str {
    parse_skill_md(text)
        .expect_err("frontmatter refused")
        .label()
}

#[test]
fn frontmatter_subset_parses_and_splits_without_executing_the_body() {
    let (front, body) = parse_skill_md(SKILL_MD).unwrap();
    assert_eq!(front.name, "alpha-review");
    assert_eq!(front.description, "Review rust changes");
    assert_eq!(front.version.as_deref(), Some("1.2.3"));
    assert_eq!(front.tags, vec!["review", "rust"]);
    assert!(body.starts_with("# Alpha review"));
    let (region, same_body) = split_skill_md(SKILL_MD).unwrap();
    assert_eq!(same_body, body);
    assert!(region.starts_with("name: alpha-review"));
    // A body that looks like frontmatter or shell is plain data.
    let text = "---\nname: a\ndescription: b\n---\n---\nname: ignored\n---\n$(rm -rf /)\n";
    let (front, body) = parse_skill_md(text).unwrap();
    assert_eq!(front.name, "a");
    assert!(body.contains("$(rm -rf /)"));
    // Minimal closing fence at end of file.
    assert!(parse_skill_md("---\nname: a\ndescription: b\n---").is_ok());
}

#[test]
fn frontmatter_rejections_use_fixed_labels() {
    assert_eq!(front_label("name: a\n"), "extension_frontmatter_missing");
    assert_eq!(
        front_label("---\r\nname: a\n---\n"),
        "extension_frontmatter_missing"
    );
    assert_eq!(
        front_label("---\nname: a\ndescription: b\n"),
        "extension_frontmatter_unterminated"
    );
    assert_eq!(front_label("---\n---\n"), "extension_frontmatter_required");
    assert_eq!(
        front_label("---\nname: a\n---\n"),
        "extension_frontmatter_required"
    );
    assert_eq!(
        front_label("---\ndescription: b\n---\n"),
        "extension_frontmatter_required"
    );
    for syntax in [
        "---\nname: a\n\ndescription: b\n---\n",
        "---\n# comment\nname: a\ndescription: b\n---\n",
        "---\nname: a\n  description: b\n---\n",
        "---\nname:a\ndescription: b\n---\n",
        "---\nName: a\ndescription: b\n---\n",
        "---\nname: a\r\ndescription: b\n---\n",
        "---\nname: a\n\tdescription: b\n---\n",
        "---\n- orphan\nname: a\ndescription: b\n---\n",
        "---\nname: a\ndescription: b\ntags:\n  - indented\n---\n",
        "---\nname: a\ndescription: b\nplain text\n---\n",
        "---\nname: a\ndescription: b\n\n---\n",
    ] {
        assert_eq!(
            front_label(syntax),
            "extension_frontmatter_syntax",
            "{syntax:?}"
        );
    }
    assert_eq!(
        front_label("---\nname: a\ndescription: b\nexec: rm\n---\n"),
        "extension_frontmatter_key"
    );
    assert_eq!(
        front_label("---\nname: a\nname: b\ndescription: b\n---\n"),
        "extension_frontmatter_duplicate"
    );
    for value in [
        "---\nname: \"a\"\ndescription: b\n---\n",
        "---\nname: 'a'\ndescription: b\n---\n",
        "---\nname: a\ndescription: |\n---\n",
        "---\nname: a\ndescription: >\n---\n",
        "---\nname: a\ndescription: [x]\n---\n",
        "---\nname: a\ndescription: {x: y}\n---\n",
        "---\nname: a\ndescription: &anchor b\n---\n",
        "---\nname: a\ndescription: *alias\n---\n",
        "---\nname: a\ndescription: !!tag b\n---\n",
        "---\nname: a\ndescription: b # comment\n---\n",
        "---\nname: a\ndescription: has: colon\n---\n",
        "---\nname: a\ndescription:\n---\n",
        "---\nname: a\ndescription: b\ntags: single\n---\n",
        "---\nname: a\ndescription: b\ntags:\n---\n",
        "---\nname: a\ndescription: b\ntags:\n- [x]\n---\n",
        "---\nname:\n- a\ndescription: b\n---\n",
    ] {
        assert_eq!(
            front_label(value),
            "extension_frontmatter_value",
            "{value:?}"
        );
    }
    assert_eq!(
        front_label("---\nname: a\ndescription: b\ntags:\n---\n"),
        "extension_frontmatter_value"
    );
    assert_eq!(
        front_label("---\nname: a\ndescription: \"quoted\"\n---\n"),
        "extension_frontmatter_value"
    );
    let big = format!(
        "---\nname: a\ndescription: b\nlicense: {}\n---\n",
        "x".repeat(5000)
    );
    assert_eq!(front_label(&big), "extension_frontmatter_size");
    let many_lines = format!(
        "---\nname: a\ndescription: b\ntags:\n{}---\n",
        "- t\n".repeat(70)
    );
    assert_eq!(front_label(&many_lines), "extension_frontmatter_size");
    let long_value = format!("---\nname: a\ndescription: {}\n---\n", "x".repeat(600));
    assert_eq!(front_label(&long_value), "extension_frontmatter_value");
    assert_eq!(
        parse_frontmatter("").unwrap_err().label(),
        "extension_frontmatter_required"
    );
}

// ---------------------------------------------------------------------------
// Package snapshot and digests
// ---------------------------------------------------------------------------

#[test]
fn valid_package_derives_stable_digests() {
    let snapshot = snapshot();
    let validated = validate_package(&snapshot).unwrap();
    assert_eq!(validated.integrity_digest, snapshot.integrity_digest);
    assert_eq!(validated.integrity_digest.len(), 64);
    assert_eq!(validated.frontmatter.as_ref().unwrap().name, "alpha-review");
    // Inventory order does not change the digest; content does.
    let mut reordered = snapshot.clone();
    reordered.files.reverse();
    assert_eq!(
        compute_integrity_digest(&reordered.manifest, &reordered.files),
        snapshot.integrity_digest
    );
    let mut changed = snapshot.clone();
    changed.files[0].sha256 = sha(b"different");
    assert_ne!(
        compute_integrity_digest(&changed.manifest, &changed.files),
        snapshot.integrity_digest
    );
    let mut renamed = snapshot.clone();
    renamed.manifest.description = "other".to_string();
    assert_ne!(
        compute_integrity_digest(&renamed.manifest, &renamed.files),
        snapshot.integrity_digest
    );
    // Authored key order does not matter (canonical manifest JSON).
    let reordered_text = {
        let value = manifest_value();
        let map = value.as_object().unwrap();
        let mut keys: Vec<&String> = map.keys().collect();
        keys.reverse();
        let body: Vec<String> = keys
            .iter()
            .map(|key| format!("{}:{}", serde_json::to_string(key).unwrap(), map[*key]))
            .collect();
        format!("{{{}}}", body.join(","))
    };
    assert_eq!(
        parse_manifest(&reordered_text).unwrap().canonical_json(),
        snapshot.manifest.canonical_json()
    );
}

#[test]
fn permission_set_digest_is_order_independent_and_sensitive() {
    let manifest = parse_manifest_value(&manifest_value()).unwrap();
    let base = compute_permission_digest(&manifest);
    let mut shuffled = manifest.clone();
    shuffled.permissions.reverse();
    shuffled.tools.reverse();
    assert_eq!(compute_permission_digest(&shuffled), base);
    let mut more = manifest.clone();
    more.permissions
        .push(synapbench_extensions::PermissionRequest {
            kind: PermissionKind::Shell,
            target: "ls".to_string(),
        });
    assert_ne!(compute_permission_digest(&more), base);
    let mut other_target = manifest.clone();
    other_target.permissions[0].target = "docs/**".to_string();
    assert_ne!(compute_permission_digest(&other_target), base);
    let mut cred = manifest.clone();
    cred.credentials.push("OTHER_API".to_string());
    assert_ne!(compute_permission_digest(&cred), base);
    let mut tool = manifest.clone();
    tool.tools.push("another-tool".to_string());
    assert_ne!(compute_permission_digest(&tool), base);
    // A change that is not a permission request does not move the digest.
    let mut text = manifest.clone();
    text.description = "different words".to_string();
    assert_eq!(compute_permission_digest(&text), base);
}

#[test]
fn package_validation_labels_follow_the_documented_order() {
    assert_eq!(
        package_label(|s| s.skill_md = "x".repeat(MAX_BODY_BYTES + 1)),
        "extension_body_size"
    );
    assert_eq!(
        package_label(|s| s.skill_md.push('\u{0}')),
        "extension_body_content"
    );
    assert_eq!(
        package_label(|s| s.skill_md.push('\u{1b}')),
        "extension_body_content"
    );
    assert_eq!(
        package_label(|s| s.files[0].path = "/abs/run.sh".to_string()),
        "extension_path"
    );
    for bad in [
        "../up.sh", "a/../b", "a//b", "./a", "a/", "a\\b", "C:/x", "a b", "",
    ] {
        assert_eq!(
            package_label(|s| s.files[0].path = bad.to_string()),
            "extension_path",
            "{bad:?}"
        );
    }
    assert_eq!(
        package_label(|s| s.files[0].size = 5 * 1024 * 1024),
        "extension_file_size"
    );
    assert_eq!(
        package_label(|s| {
            for index in 0..10 {
                s.files.push(FileEntry {
                    path: format!("assets/big{index}.bin"),
                    size: 4 * 1024 * 1024,
                    sha256: sha(b"x"),
                    kind: FileKind::Asset,
                });
            }
        }),
        "extension_package_size"
    );
    assert_eq!(
        package_label(|s| s.files[0].sha256 = "ABC".to_string()),
        "extension_file_hash"
    );
    assert_eq!(
        package_label(|s| s.files[0].sha256 = sha(b"x").to_uppercase()),
        "extension_file_hash"
    );
    // Each label runs over the whole inventory before the next label: a later
    // entry with a bad path wins over an earlier entry's bad hash.
    assert_eq!(
        package_label(|s| {
            s.files[0].sha256 = "ABC".to_string();
            s.files[1].path = "../escape.sh".to_string();
        }),
        "extension_path"
    );
    assert_eq!(
        package_label(|s| s.files[0].kind = FileKind::Instructions),
        "extension_file_kind"
    );
    assert_eq!(
        package_label(|s| s.files[1].kind = FileKind::Other),
        "extension_file_kind"
    );
    assert_eq!(
        package_label(|s| {
            let mut extra = s.files[0].clone();
            extra.path = "SCRIPTS/RUN.sh".to_string();
            s.files.push(extra);
        }),
        "extension_path_duplicate"
    );
    assert_eq!(
        package_label(|s| {
            let extra = s.files[0].clone();
            s.files.push(extra);
        }),
        "extension_path_duplicate"
    );
    assert_eq!(
        package_label(|s| {
            s.files.truncate(1);
        }),
        "extension_skill_missing"
    );
    assert_eq!(
        package_label(|s| s.skill_md.clear()),
        "extension_skill_missing"
    );
    // Tampered body (hash and size bound to the inventory).
    assert_eq!(
        package_label(|s| s.skill_md = SKILL_MD.replace("carefully", "quickly")),
        "extension_integrity_mismatch"
    );
    assert_eq!(
        package_label(|s| s.files[1].size += 1),
        "extension_integrity_mismatch"
    );
    // Entry point not inventoried.
    assert_eq!(
        package_label(|s| {
            s.files.remove(0);
        }),
        "extension_entry_point"
    );
    // Frontmatter problems surface as frontmatter labels, then mismatches.
    assert_eq!(
        package_label(|s| {
            s.skill_md = "---\nname: alpha-review\n---\nbody\n".to_string();
            s.files[1].size = s.skill_md.len() as u64;
            s.files[1].sha256 = sha(s.skill_md.as_bytes());
            redigest(s);
        }),
        "extension_frontmatter_required"
    );
    assert_eq!(
        package_label(|s| {
            s.skill_md = SKILL_MD.replace("name: alpha-review", "name: other-name");
            s.files[1].size = s.skill_md.len() as u64;
            s.files[1].sha256 = sha(s.skill_md.as_bytes());
            redigest(s);
        }),
        "extension_frontmatter_mismatch"
    );
    assert_eq!(
        package_label(|s| {
            s.skill_md = SKILL_MD.replace("version: 1.2.3", "version: 9.9.9");
            s.files[1].size = s.skill_md.len() as u64;
            s.files[1].sha256 = sha(s.skill_md.as_bytes());
            redigest(s);
        }),
        "extension_frontmatter_mismatch"
    );
    // Digest format and mismatch.
    assert_eq!(
        package_label(|s| s.integrity_digest = "short".to_string()),
        "extension_digest_format"
    );
    assert_eq!(
        package_label(|s| s.integrity_digest = "0".repeat(64)),
        "extension_integrity_mismatch"
    );
    assert_eq!(
        package_label(|s| s.manifest.description = "tampered".to_string()),
        "extension_integrity_mismatch"
    );
    assert_eq!(FILE_KIND_ORDER.len(), 6);
}

#[test]
fn non_skill_packages_validate_without_a_body() {
    let mut value = manifest_value();
    value["type"] = json!("tool");
    value["entry_points"] = json!([{"kind": "executable", "path": "bin/tool"}]);
    let manifest = parse_manifest_value(&value).unwrap();
    let files = vec![FileEntry {
        path: "bin/tool".to_string(),
        size: 3,
        sha256: sha(b"abc"),
        kind: FileKind::Other,
    }];
    let digest = compute_integrity_digest(&manifest, &files);
    let snapshot = PackageSnapshot {
        manifest,
        files,
        skill_md: String::new(),
        integrity_digest: digest,
    };
    let validated = validate_package(&snapshot).unwrap();
    assert!(validated.frontmatter.is_none());
    // A body without an inventoried SKILL.md is a mismatch.
    let mut with_body = snapshot.clone();
    with_body.skill_md = "stray".to_string();
    assert_eq!(
        validate_package(&with_body).unwrap_err().label(),
        "extension_integrity_mismatch"
    );
}

#[test]
fn snapshot_json_decoding_checks_keys_and_round_trips() {
    let snapshot = snapshot();
    let text = serde_json::to_string(&snapshot.to_value()).unwrap();
    let decoded = parse_package_snapshot(&text).unwrap();
    assert_eq!(decoded, snapshot);
    validate_package(&decoded).unwrap();

    let mut value = snapshot.to_value();
    value["extra"] = json!(1);
    assert_eq!(
        parse_package_snapshot(&value.to_string())
            .unwrap_err()
            .label(),
        "extension_snapshot_unknown_key"
    );
    let mut value = snapshot.to_value();
    value.as_object_mut().unwrap().remove("files");
    assert_eq!(
        parse_package_snapshot(&value.to_string())
            .unwrap_err()
            .label(),
        "extension_snapshot_missing_key"
    );
    let mut value = snapshot.to_value();
    value["files"][0]["extra"] = json!(1);
    assert_eq!(
        parse_package_snapshot(&value.to_string())
            .unwrap_err()
            .label(),
        "extension_snapshot_unknown_key"
    );
    let mut value = snapshot.to_value();
    value["files"][0]["kind"] = json!("binary");
    assert_eq!(
        parse_package_snapshot(&value.to_string())
            .unwrap_err()
            .label(),
        "extension_file_kind"
    );
    let mut value = snapshot.to_value();
    value["manifest"]["surprise"] = json!(true);
    assert_eq!(
        parse_package_snapshot(&value.to_string())
            .unwrap_err()
            .label(),
        "extension_manifest_unknown_key"
    );
    assert_eq!(
        parse_package_snapshot("nope").unwrap_err().label(),
        "extension_snapshot_parse"
    );
    let huge = format!("{{\"x\":\"{}\"}}", "a".repeat(1024 * 1024));
    assert_eq!(
        parse_package_snapshot(&huge).unwrap_err().label(),
        "extension_snapshot_size"
    );
}

// ---------------------------------------------------------------------------
// Scope resolution
// ---------------------------------------------------------------------------

fn rule(kind: ScopeKind, id: &str, state: ActivationState) -> ScopeRule {
    ScopeRule {
        scope: ScopeRef::new(kind, id),
        state,
    }
}

#[test]
fn scope_order_is_broadest_to_narrowest() {
    let labels: Vec<&str> = SCOPE_KIND_ORDER.iter().map(|kind| kind.as_str()).collect();
    assert_eq!(
        labels,
        [
            "global", "project", "agent", "workflow", "task", "session", "request"
        ]
    );
    for (index, kind) in SCOPE_KIND_ORDER.iter().enumerate() {
        assert_eq!(usize::from(kind.rank()), index);
        assert_eq!(ScopeKind::from_label(kind.as_str()), Some(*kind));
    }
    let context = ScopeContext::project("p1")
        .with_agent("a1")
        .with_request("r1");
    let scopes: Vec<String> = context
        .applicable_scopes()
        .iter()
        .map(|scope| format!("{}:{}", scope.kind.as_str(), scope.id))
        .collect();
    assert_eq!(
        scopes,
        ["global:global", "project:p1", "agent:a1", "request:r1"]
    );
}

#[test]
fn scope_resolution_table_narrower_cannot_weaken_broader() {
    use ActivationState::{Active, Deactivated, Revoked};
    use Availability::{Active as Yes, Denied, Inactive};
    let full = ScopeContext::project("p1")
        .with_agent("a1")
        .with_workflow("w1")
        .with_task("t1")
        .with_session("s1")
        .with_request("r1");
    let project_only = ScopeContext::project("p1");
    let table: Vec<(&str, Vec<ScopeRule>, &ScopeContext, Availability)> = vec![
        ("no rules is inactive", vec![], &full, Inactive),
        (
            "project active",
            vec![rule(ScopeKind::Project, "p1", Active)],
            &project_only,
            Yes,
        ),
        (
            "project active applies to narrower contexts",
            vec![rule(ScopeKind::Project, "p1", Active)],
            &full,
            Yes,
        ),
        (
            "other project's rule does not apply",
            vec![rule(ScopeKind::Project, "p2", Active)],
            &full,
            Inactive,
        ),
        (
            "agent active needs the agent in context",
            vec![rule(ScopeKind::Agent, "a1", Active)],
            &project_only,
            Inactive,
        ),
        (
            "agent active with matching agent",
            vec![rule(ScopeKind::Agent, "a1", Active)],
            &full,
            Yes,
        ),
        (
            "agent active for a different agent",
            vec![rule(ScopeKind::Agent, "a2", Active)],
            &full,
            Inactive,
        ),
        (
            "project revoked denies narrower task activation",
            vec![
                rule(ScopeKind::Project, "p1", Revoked),
                rule(ScopeKind::Task, "t1", Active),
            ],
            &full,
            Denied,
        ),
        (
            "project revoked denies request activation",
            vec![
                rule(ScopeKind::Request, "r1", Active),
                rule(ScopeKind::Project, "p1", Revoked),
            ],
            &full,
            Denied,
        ),
        (
            "agent revoked denies project activation inside that agent",
            vec![
                rule(ScopeKind::Project, "p1", Active),
                rule(ScopeKind::Agent, "a1", Revoked),
            ],
            &full,
            Denied,
        ),
        (
            "agent revoked does not affect other agents",
            vec![
                rule(ScopeKind::Project, "p1", Active),
                rule(ScopeKind::Agent, "a2", Revoked),
            ],
            &full,
            Yes,
        ),
        (
            "workflow revoked denies session activation",
            vec![
                rule(ScopeKind::Session, "s1", Active),
                rule(ScopeKind::Workflow, "w1", Revoked),
            ],
            &full,
            Denied,
        ),
        (
            "session revoked restricts task activation",
            vec![
                rule(ScopeKind::Task, "t1", Active),
                rule(ScopeKind::Session, "s1", Revoked),
            ],
            &full,
            Denied,
        ),
        (
            "request revoked restricts everything above",
            vec![
                rule(ScopeKind::Project, "p1", Active),
                rule(ScopeKind::Request, "r1", Revoked),
            ],
            &full,
            Denied,
        ),
        (
            "global revoked denies project activation",
            vec![
                rule(ScopeKind::Global, "global", Revoked),
                rule(ScopeKind::Project, "p1", Active),
            ],
            &project_only,
            Denied,
        ),
        (
            "deactivated project leaves narrower activation intact",
            vec![
                rule(ScopeKind::Project, "p1", Deactivated),
                rule(ScopeKind::Task, "t1", Active),
            ],
            &full,
            Yes,
        ),
        (
            "deactivated alone is inactive",
            vec![rule(ScopeKind::Project, "p1", Deactivated)],
            &full,
            Inactive,
        ),
        (
            "revoked alone is denied",
            vec![rule(ScopeKind::Session, "s1", Revoked)],
            &full,
            Denied,
        ),
        (
            "revoked rule outside the context is ignored",
            vec![
                rule(ScopeKind::Session, "s2", Revoked),
                rule(ScopeKind::Project, "p1", Active),
            ],
            &full,
            Yes,
        ),
    ];
    for (name, rules, context, expected) in table {
        assert_eq!(resolve_availability(&rules, context), expected, "{name}");
        // Rule order must never matter.
        let mut reversed = rules.clone();
        reversed.reverse();
        assert_eq!(
            resolve_availability(&reversed, context),
            expected,
            "{name} reversed"
        );
    }
}

#[test]
fn activation_scope_validation_and_restriction_check() {
    assert!(validate_activation_scope(&ScopeRef::project("p1"), "p1").is_ok());
    assert!(validate_activation_scope(&ScopeRef::new(ScopeKind::Agent, "a1"), "p1").is_ok());
    for bad in [
        ScopeRef::global(),
        ScopeRef::project("p2"),
        ScopeRef::new(ScopeKind::Task, ""),
        ScopeRef::new(ScopeKind::Task, "bad id"),
    ] {
        assert_eq!(
            validate_activation_scope(&bad, "p1").unwrap_err().label(),
            "extension_scope_invalid"
        );
    }
    let revoked_project = vec![rule(ScopeKind::Project, "p1", ActivationState::Revoked)];
    for requested in [
        ScopeRef::project("p1"),
        ScopeRef::new(ScopeKind::Agent, "a1"),
        ScopeRef::new(ScopeKind::Request, "r1"),
    ] {
        assert_eq!(
            check_activation_allowed(&revoked_project, &requested, "p1")
                .unwrap_err()
                .label(),
            "extension_scope_restricted"
        );
    }
    let revoked_agent = vec![rule(ScopeKind::Agent, "a1", ActivationState::Revoked)];
    assert!(check_activation_allowed(&revoked_agent, &ScopeRef::project("p1"), "p1").is_ok());
    assert!(
        check_activation_allowed(&revoked_agent, &ScopeRef::new(ScopeKind::Agent, "a2"), "p1")
            .is_ok()
    );
    assert_eq!(
        check_activation_allowed(&revoked_agent, &ScopeRef::new(ScopeKind::Agent, "a1"), "p1")
            .unwrap_err()
            .label(),
        "extension_scope_restricted"
    );
    let deactivated = vec![rule(ScopeKind::Project, "p1", ActivationState::Deactivated)];
    assert!(check_activation_allowed(&deactivated, &ScopeRef::project("p1"), "p1").is_ok());
    // Context validation.
    assert!(
        ScopeContext::project("p1")
            .with_agent("a1")
            .validate()
            .is_ok()
    );
    assert_eq!(
        ScopeContext::project("global")
            .validate()
            .unwrap_err()
            .label(),
        "extension_scope_invalid"
    );
    assert_eq!(
        ScopeContext::project("p1")
            .with_task("bad id")
            .validate()
            .unwrap_err()
            .label(),
        "extension_scope_invalid"
    );
}

// ---------------------------------------------------------------------------
// Catalog and exposure
// ---------------------------------------------------------------------------

fn candidate(
    id: &str,
    languages: &[&str],
    phases: &[&str],
    roles: &[&str],
    tools: &[&str],
    availability: Availability,
) -> CatalogCandidate {
    let mut value = manifest_value();
    value["id"] = json!(id);
    value["activation"] = json!({"languages": languages, "phases": phases, "roles": roles});
    value["tools"] = json!(tools);
    let manifest = parse_manifest_value(&value).unwrap();
    CatalogCandidate {
        metadata: CatalogMetadata::from_manifest(&manifest, InstallScope::Project, 400),
        state: InstallState::InstalledDisabled,
        availability,
    }
}

#[test]
fn catalog_filters_sort_deterministically_and_hold_metadata_only() {
    let candidates = vec![
        candidate(
            "zeta",
            &["rust"],
            &["review"],
            &[],
            &["z-tool"],
            Availability::Active,
        ),
        candidate(
            "alpha",
            &["python"],
            &[],
            &["reviewer"],
            &[],
            Availability::Inactive,
        ),
        candidate("mid", &[], &[], &[], &[], Availability::Denied),
    ];
    let all = filter_catalog(&candidates, &CatalogFilter::default());
    let ids: Vec<&str> = all
        .iter()
        .map(|e| e.metadata.extension_id.as_str())
        .collect();
    assert_eq!(ids, ["alpha", "mid", "zeta"]);
    let by = |filter: CatalogFilter| -> Vec<String> {
        filter_catalog(&candidates, &filter)
            .iter()
            .map(|e| e.metadata.extension_id.clone())
            .collect()
    };
    assert_eq!(
        by(CatalogFilter {
            language: Some("rust".into()),
            ..CatalogFilter::default()
        }),
        ["mid", "zeta"]
    );
    assert_eq!(
        by(CatalogFilter {
            language: Some("python".into()),
            ..CatalogFilter::default()
        }),
        ["alpha", "mid"]
    );
    assert_eq!(
        by(CatalogFilter {
            phase: Some("review".into()),
            ..CatalogFilter::default()
        }),
        ["alpha", "mid", "zeta"]
    );
    assert_eq!(
        by(CatalogFilter {
            phase: Some("deploy".into()),
            ..CatalogFilter::default()
        }),
        ["alpha", "mid"]
    );
    assert_eq!(
        by(CatalogFilter {
            role: Some("reviewer".into()),
            ..CatalogFilter::default()
        }),
        ["alpha", "mid", "zeta"]
    );
    assert_eq!(
        by(CatalogFilter {
            role: Some("planner".into()),
            ..CatalogFilter::default()
        }),
        ["mid", "zeta"]
    );
    assert_eq!(
        by(CatalogFilter {
            extension_type: Some(ExtensionType::Tool),
            ..CatalogFilter::default()
        }),
        Vec::<String>::new()
    );
    assert_eq!(
        by(CatalogFilter {
            requested_names: vec!["mid".into(), "missing".into()],
            language: Some("python".into()),
            ..CatalogFilter::default()
        }),
        ["mid"]
    );
    assert_eq!(
        by(CatalogFilter {
            only_active: true,
            ..CatalogFilter::default()
        }),
        ["zeta"]
    );
    // Overhead is estimated from bytes: one token per four bytes, rounded up.
    assert_eq!(estimate_tokens(0), 0);
    assert_eq!(estimate_tokens(1), 1);
    assert_eq!(estimate_tokens(4), 1);
    assert_eq!(estimate_tokens(5), 2);
    assert_eq!(all[0].metadata.estimated_instruction_tokens, 100);
    assert!(all[0].metadata.estimated_metadata_tokens > 0);
}

#[test]
fn exposure_lists_only_active_relevant_activatable_installs() {
    let mut disabled = candidate("disabled", &[], &[], &[], &[], Availability::Active);
    disabled.state = InstallState::Disabled;
    let mut tool = candidate("tool-ext", &[], &[], &[], &[], Availability::Active);
    tool.metadata.extension_type = ExtensionType::Tool;
    let candidates = vec![
        candidate(
            "zeta",
            &["rust"],
            &[],
            &[],
            &["z-tool", "y-tool"],
            Availability::Active,
        ),
        candidate("alpha", &[], &[], &[], &[], Availability::Active),
        candidate(
            "idle",
            &[],
            &[],
            &[],
            &["idle-tool"],
            Availability::Inactive,
        ),
        candidate(
            "blocked",
            &[],
            &[],
            &[],
            &["blocked-tool"],
            Availability::Denied,
        ),
        candidate(
            "python-only",
            &["python"],
            &[],
            &[],
            &[],
            Availability::Active,
        ),
        disabled,
        tool,
    ];
    let empty = project_exposure(&[], &CatalogFilter::default());
    assert!(empty.items.is_empty());
    assert_eq!(empty.total_estimated_tokens, 0);

    let projection = project_exposure(
        &candidates,
        &CatalogFilter {
            language: Some("rust".into()),
            ..CatalogFilter::default()
        },
    );
    let ids: Vec<&str> = projection
        .items
        .iter()
        .map(|i| i.extension_id.as_str())
        .collect();
    assert_eq!(ids, ["alpha", "zeta"]);
    assert_eq!(projection.items[1].tool_names, vec!["z-tool", "y-tool"]);
    let sum: u32 = projection.items.iter().map(|i| i.estimated_tokens).sum();
    assert_eq!(projection.total_estimated_tokens, sum);
    assert!(projection.items.iter().all(|i| i.estimated_tokens > 100));

    let named = project_exposure(
        &candidates,
        &CatalogFilter {
            requested_names: vec!["python-only".into(), "idle".into()],
            ..CatalogFilter::default()
        },
    );
    let ids: Vec<&str> = named
        .items
        .iter()
        .map(|i| i.extension_id.as_str())
        .collect();
    assert_eq!(ids, ["python-only"]);
}

#[test]
fn inventory_count_limit_is_enforced_at_decode_and_validation() {
    let mut snapshot = snapshot();
    for index in 0..257 {
        snapshot.files.push(FileEntry {
            path: format!("assets/file{index}.bin"),
            size: 1,
            sha256: sha(b"x"),
            kind: FileKind::Asset,
        });
    }
    assert_eq!(
        validate_package(&snapshot).unwrap_err().label(),
        "extension_file_limit"
    );
    let text = serde_json::to_string(&snapshot.to_value()).unwrap();
    assert_eq!(
        parse_package_snapshot(&text).unwrap_err().label(),
        "extension_file_limit"
    );
}

#[test]
fn manifest_collection_and_range_bounds_are_enforced() {
    let many = |count: usize, prefix: &str| -> Vec<String> {
        (0..count).map(|i| format!("{prefix}{i}")).collect()
    };
    assert_eq!(
        manifest_label(|v| v["credentials"] = json!(many(17, "cred"))),
        "extension_credential"
    );
    assert!(
        parse_manifest_value(&{
            let mut v = manifest_value();
            v["credentials"] = json!(many(16, "cred"));
            v
        })
        .is_ok()
    );
    assert_eq!(
        manifest_label(|v| v["config_keys"] = json!(many(33, "key"))),
        "extension_config_key"
    );
    assert_eq!(
        manifest_label(|v| v["activation"]["phases"] = json!(many(17, "phase"))),
        "extension_activation_filter"
    );
    let deps = |count: usize| -> Vec<Value> {
        (0..count)
            .map(|i| json!({"id": format!("dep-{i}"), "version": "1.0.0"}))
            .collect()
    };
    assert_eq!(
        manifest_label(|v| v["dependencies"] = json!(deps(17))),
        "extension_dependency"
    );
    assert_eq!(
        manifest_label(|v| v["dependencies"] = json!([
            {"id": "dep-a", "version": "1.0.0"},
            {"id": "dep-a", "version": "1.0.1"}
        ])),
        "extension_dependency"
    );
    assert_eq!(
        manifest_label(|v| v["dependencies"] = json!([{"id": "dep-a", "version": "^1.0"}])),
        "extension_dependency"
    );
    let entries: Vec<Value> = std::iter::once(json!({"kind": "instructions", "path": "SKILL.md"}))
        .chain((0..16).map(|i| json!({"kind": "script", "path": format!("scripts/run{i}.sh")})))
        .collect();
    assert_eq!(
        manifest_label(|v| v["entry_points"] = json!(entries)),
        "extension_entry_point"
    );
    assert_eq!(
        manifest_label(|v| v["resource_limits"]["max_context_tokens"] = json!(100_001)),
        "extension_resource_limit"
    );
    assert_eq!(
        manifest_label(|v| v["resource_limits"]["max_memory_mb"] = json!(8193)),
        "extension_resource_limit"
    );
    // Frontmatter list items are bounded separately from the line count.
    let tags = format!(
        "---\nname: a\ndescription: b\ntags:\n{}---\n",
        "- t\n".repeat(17)
    );
    assert_eq!(front_label(&tags), "extension_frontmatter_size");
    let tags_ok = format!(
        "---\nname: a\ndescription: b\ntags:\n{}---\n",
        "- t\n".repeat(16)
    );
    assert!(parse_skill_md(&tags_ok).is_ok());
}
