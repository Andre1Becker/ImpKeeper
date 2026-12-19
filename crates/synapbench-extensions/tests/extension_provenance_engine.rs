use serde_json::{Value, json};
use synapbench_extensions::{
    ADVISORY_KIND_ORDER, ADVISORY_SEVERITY_ORDER, AdvisoryKind, AdvisorySeverity,
    COMPATIBILITY_LABEL_ORDER, COMPATIBILITY_TARGET_ORDER, CompatibilityLabel, CompatibilityTarget,
    EXTENSION_TELEMETRY_KIND_ORDER, EXTENSION_TELEMETRY_LABEL_ORDER,
    EXTENSION_TELEMETRY_OUTCOME_ORDER, ExtensionTelemetryDraft, ExtensionTelemetrySummary,
    MAX_COMPATIBILITY_ASSESSMENT_BYTES, MAX_PROVENANCE_BYTES, PROVENANCE_SOURCE_KIND_ORDER,
    SDK_CAPABILITY_ORDER, SDK_KIND_ORDER, SdkKind, TRUST_CLASS_ORDER, TrustClass,
    aggregate_compatibility_label, effective_trust_class, extension_telemetry_status,
    parse_advisory, parse_compatibility_assessment, parse_provenance, parse_registry_entry,
    parse_sdk_descriptor, validate_dev_session_lists, validate_extension_telemetry_draft,
};

fn digest(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

fn compatibility() -> Value {
    json!({
        "schema_version": 1,
        "target": "hermes",
        "target_version": "2026.12",
        "integrity_digest": digest('a'),
        "components": {
            "instructions": {"label": "fully_compatible", "note": "direct"},
            "skills": {"label": "adapted", "note": "paths normalized"},
            "commands": {"label": "partially_compatible", "note": "no commands"},
            "hooks": {"label": "requires_configuration", "note": "manual mapping"},
            "configuration": {"label": "fully_compatible", "note": "none"}
        },
        "evidence_ref": "fixture-evidence"
    })
}

#[test]
fn compatibility_labels_targets_and_worst_aggregation_are_fixed() {
    assert_eq!(COMPATIBILITY_TARGET_ORDER.len(), 7);
    assert_eq!(COMPATIBILITY_LABEL_ORDER.len(), 6);
    let assessment = parse_compatibility_assessment(&compatibility().to_string()).unwrap();
    assert_eq!(assessment.target, CompatibilityTarget::Hermes);
    assert_eq!(
        assessment.overall_label(),
        CompatibilityLabel::RequiresConfiguration
    );
    assert_eq!(
        aggregate_compatibility_label(&[CompatibilityLabel::FullyCompatible]),
        CompatibilityLabel::FullyCompatible
    );
    assert_eq!(
        aggregate_compatibility_label(&[
            CompatibilityLabel::Adapted,
            CompatibilityLabel::Blocked,
            CompatibilityLabel::Unsupported
        ]),
        CompatibilityLabel::Blocked
    );
    for target in COMPATIBILITY_TARGET_ORDER {
        assert_eq!(
            CompatibilityTarget::from_label(target.as_str()),
            Some(target)
        );
    }
    for label in COMPATIBILITY_LABEL_ORDER {
        assert_eq!(CompatibilityLabel::from_label(label.as_str()), Some(label));
    }
}

#[test]
fn compatibility_validation_labels_follow_the_documented_order() {
    let label = |value: &Value| {
        parse_compatibility_assessment(&value.to_string())
            .unwrap_err()
            .label()
    };
    let huge = format!(
        "{{\"padding\":\"{}\"}}",
        "x".repeat(MAX_COMPATIBILITY_ASSESSMENT_BYTES)
    );
    assert_eq!(
        parse_compatibility_assessment(&huge).unwrap_err().label(),
        "extension_compatibility_size"
    );
    assert_eq!(
        parse_compatibility_assessment("[]").unwrap_err().label(),
        "extension_compatibility_parse"
    );
    let mut value = compatibility();
    value["surprise"] = json!(true);
    assert_eq!(label(&value), "extension_compatibility_unknown_key");
    let mut value = compatibility();
    value.as_object_mut().unwrap().remove("components");
    assert_eq!(label(&value), "extension_compatibility_missing_key");
    let mut value = compatibility();
    value["components"]["hooks"]
        .as_object_mut()
        .unwrap()
        .remove("note");
    assert_eq!(label(&value), "extension_compatibility_component");
    let mut value = compatibility();
    value["components"]["extra"] = json!({"label": "adapted", "note": "x"});
    assert_eq!(label(&value), "extension_compatibility_component");
    let mut value = compatibility();
    value["schema_version"] = json!(2);
    assert_eq!(label(&value), "extension_compatibility_schema");
    let mut value = compatibility();
    value["target"] = json!("unknown_target");
    assert_eq!(label(&value), "extension_compatibility_target");
    let mut value = compatibility();
    value["target_version"] = json!("bad token/with spaces");
    assert_eq!(label(&value), "extension_compatibility_target_version");
    let mut value = compatibility();
    value["components"]["skills"]["label"] = json!("mostly_fine");
    assert_eq!(label(&value), "extension_compatibility_label");
    let mut value = compatibility();
    value["components"]["skills"]["note"] = json!("bad\nnote");
    assert_eq!(label(&value), "extension_compatibility_field");
    let mut value = compatibility();
    value["integrity_digest"] = json!("short");
    assert_eq!(label(&value), "extension_compatibility_digest");
    let mut value = compatibility();
    value["evidence_ref"] = json!("bad reference/with slash");
    assert_eq!(label(&value), "extension_compatibility_evidence");
}

fn provenance() -> Value {
    json!({
        "schema_version": 1,
        "trust_class": "local",
        "source": {"kind": "local_directory", "reference": "fixtures-extensions"},
        "revision": "fixture-rev-1",
        "integrity_digest": digest('a'),
        "dependency_provenance": [
            {"id": "dep-one", "version": "1.0.0", "integrity_digest": digest('b')}
        ],
        "license": "Apache-2.0",
        "signatures": [],
        "local_edited": false
    })
}

#[test]
fn provenance_trust_class_invariants_are_enforced() {
    let base = parse_provenance(&provenance().to_string(), Some(&digest('a'))).unwrap();
    assert_eq!(base.trust_class, TrustClass::Local);
    assert_eq!(base.source.kind.as_str(), "local_directory");
    assert_eq!(TRUST_CLASS_ORDER.len(), 7);
    assert_eq!(PROVENANCE_SOURCE_KIND_ORDER.len(), 6);

    let mut verified = provenance();
    verified["trust_class"] = json!("verified");
    assert_eq!(
        parse_provenance(&verified.to_string(), None)
            .unwrap_err()
            .label(),
        "extension_provenance_trust"
    );
    verified["publisher"] = json!("fixture-publisher");
    assert_eq!(
        parse_provenance(&verified.to_string(), None)
            .unwrap_err()
            .label(),
        "extension_provenance_trust"
    );
    verified["signatures"] = json!(["fixture-signer"]);
    let parsed = parse_provenance(&verified.to_string(), None).unwrap();
    assert_eq!(parsed.trust_class, TrustClass::Verified);
    let mut verified_diff = verified.clone();
    verified_diff["base_digest"] = json!(digest('f'));
    assert_eq!(
        parse_provenance(&verified_diff.to_string(), None)
            .unwrap_err()
            .label(),
        "extension_provenance_trust"
    );
    let mut verified_same = verified.clone();
    verified_same["base_digest"] = json!(digest('a'));
    assert!(parse_provenance(&verified_same.to_string(), None).is_ok());

    let mut trusted = provenance();
    trusted["trust_class"] = json!("trusted_publisher");
    assert_eq!(
        parse_provenance(&trusted.to_string(), None)
            .unwrap_err()
            .label(),
        "extension_provenance_trust"
    );
    trusted["publisher"] = json!("fixture-publisher");
    assert!(parse_provenance(&trusted.to_string(), None).is_ok());
    let mut trusted_diff = trusted.clone();
    trusted_diff["base_digest"] = json!(digest('f'));
    assert_eq!(
        parse_provenance(&trusted_diff.to_string(), None)
            .unwrap_err()
            .label(),
        "extension_provenance_trust"
    );
    let mut trusted_same = trusted.clone();
    trusted_same["base_digest"] = json!(digest('a'));
    assert!(parse_provenance(&trusted_same.to_string(), None).is_ok());

    let mut modified = provenance();
    modified["trust_class"] = json!("modified");
    assert_eq!(
        parse_provenance(&modified.to_string(), None)
            .unwrap_err()
            .label(),
        "extension_provenance_trust"
    );
    modified["base_digest"] = json!(digest('a'));
    modified["local_edited"] = json!(true);
    assert_eq!(
        parse_provenance(&modified.to_string(), None)
            .unwrap_err()
            .label(),
        "extension_provenance_trust"
    );
    modified["base_digest"] = json!(digest('c'));
    assert!(parse_provenance(&modified.to_string(), None).is_ok());

    let mut local_diff = provenance();
    local_diff["base_digest"] = json!(digest('c'));
    assert_eq!(
        parse_provenance(&local_diff.to_string(), None)
            .unwrap_err()
            .label(),
        "extension_provenance_trust"
    );
    assert_eq!(
        parse_provenance(&provenance().to_string(), Some(&digest('f')))
            .unwrap_err()
            .label(),
        "extension_provenance_digest"
    );
}

#[test]
fn provenance_validation_labels_follow_the_documented_order() {
    let label = |value: &Value| {
        parse_provenance(&value.to_string(), None)
            .unwrap_err()
            .label()
    };
    let huge = format!("{{\"padding\":\"{}\"}}", "x".repeat(MAX_PROVENANCE_BYTES));
    assert_eq!(
        parse_provenance(&huge, None).unwrap_err().label(),
        "extension_provenance_size"
    );
    assert_eq!(
        parse_provenance("[]", None).unwrap_err().label(),
        "extension_provenance_parse"
    );
    let mut value = provenance();
    value["surprise"] = json!(true);
    assert_eq!(label(&value), "extension_provenance_unknown_key");
    let mut value = provenance();
    value.as_object_mut().unwrap().remove("license");
    assert_eq!(label(&value), "extension_provenance_missing_key");
    let mut value = provenance();
    value["schema_version"] = json!(2);
    assert_eq!(label(&value), "extension_provenance_schema");
    let mut value = provenance();
    value["trust_class"] = json!("unknown");
    assert_eq!(label(&value), "extension_provenance_trust");
    let mut value = provenance();
    value["source"]["kind"] = json!("ftp");
    assert_eq!(label(&value), "extension_provenance_source");
    let mut value = provenance();
    value["source"]["reference"] = json!("bad/slash");
    assert_eq!(label(&value), "extension_provenance_source");
    let mut value = provenance();
    value["revision"] = json!("bad/slash");
    assert_eq!(label(&value), "extension_provenance_revision");
    let mut value = provenance();
    value["integrity_digest"] = json!("short");
    assert_eq!(label(&value), "extension_provenance_digest");
    let mut value = provenance();
    value["base_digest"] = json!("short");
    assert_eq!(label(&value), "extension_provenance_base_digest");
    let mut value = provenance();
    value["dependency_provenance"] = json!([
        {"id": "dep-one", "version": "1.0.0", "integrity_digest": digest('b')},
        {"id": "dep-one", "version": "1.0.0", "integrity_digest": digest('c')}
    ]);
    assert_eq!(label(&value), "extension_provenance_dependency");
    let mut value = provenance();
    value["license"] = json!("license with spaces");
    assert_eq!(label(&value), "extension_provenance_license");
    let mut value = provenance();
    value["signatures"] = json!(["one", "one"]);
    assert_eq!(label(&value), "extension_provenance_signature");
    let mut value = provenance();
    value["publisher"] = json!("bad publisher/slash");
    assert_eq!(label(&value), "extension_provenance_publisher");
    let mut value = provenance();
    value["local_edited"] = json!("yes");
    assert_eq!(label(&value), "extension_provenance_field");
}

fn advisory() -> Value {
    json!({
        "schema_version": 1,
        "advisory_id": "advisory-alpha-1",
        "kind": "advisory",
        "extension_id": "alpha-review",
        "version": "1.0.0",
        "severity": "medium",
        "reason": "fixture_note",
        "issuer": "fixture-issuer"
    })
}

#[test]
fn advisory_vocabulary_and_validation_are_strict() {
    let parsed = parse_advisory(&advisory().to_string()).unwrap();
    assert_eq!(parsed.kind, AdvisoryKind::Advisory);
    assert_eq!(parsed.severity, AdvisorySeverity::Medium);
    assert_eq!(ADVISORY_KIND_ORDER.len(), 2);
    assert_eq!(ADVISORY_SEVERITY_ORDER.len(), 5);
    let mut revocation = advisory();
    revocation["kind"] = json!("revocation");
    revocation["integrity_digest"] = json!(digest('a'));
    assert_eq!(
        parse_advisory(&revocation.to_string()).unwrap().kind,
        AdvisoryKind::Revocation
    );
    assert_eq!(
        effective_trust_class(Some(TrustClass::Local), false),
        Some(TrustClass::Local)
    );
    assert_eq!(
        effective_trust_class(Some(TrustClass::Verified), true),
        Some(TrustClass::Quarantined)
    );
    assert_eq!(
        effective_trust_class(None, true),
        Some(TrustClass::Quarantined)
    );
    let label = |value: &Value| parse_advisory(&value.to_string()).unwrap_err().label();
    let mut value = advisory();
    value["extra"] = json!(true);
    assert_eq!(label(&value), "extension_advisory_unknown_key");
    let mut value = advisory();
    value.as_object_mut().unwrap().remove("issuer");
    assert_eq!(label(&value), "extension_advisory_missing_key");
    let mut value = advisory();
    value["schema_version"] = json!(2);
    assert_eq!(label(&value), "extension_advisory_schema");
    let mut value = advisory();
    value["advisory_id"] = json!("bad/id");
    assert_eq!(label(&value), "extension_advisory_id");
    let mut value = advisory();
    value["kind"] = json!("notice");
    assert_eq!(label(&value), "extension_advisory_kind");
    let mut value = advisory();
    value["extension_id"] = json!("Bad Id");
    assert_eq!(label(&value), "extension_advisory_extension");
    let mut value = advisory();
    value["version"] = json!("1.0");
    assert_eq!(label(&value), "extension_advisory_version");
    let mut value = advisory();
    value["integrity_digest"] = json!("short");
    assert_eq!(label(&value), "extension_advisory_digest");
    let mut value = advisory();
    value["severity"] = json!("urgent");
    assert_eq!(label(&value), "extension_advisory_severity");
    let mut value = advisory();
    value["reason"] = json!("bad reason");
    assert_eq!(label(&value), "extension_advisory_reason");
    let mut value = advisory();
    value["issuer"] = json!("bad issuer");
    assert_eq!(label(&value), "extension_advisory_issuer");
}

fn registry() -> Value {
    json!({
        "schema_version": 1,
        "registry_source": "fixture-registry",
        "extension_id": "alpha-review",
        "version": "1.0.0",
        "type": "skill",
        "name": "Alpha review",
        "description": "Fixture skill package used for offline registry checks",
        "author": "fixture-author",
        "license": "Apache-2.0",
        "trust_class": "community",
        "dependencies": [],
        "permissions": [{"kind": "file_read", "target": "src/**"}],
        "tool_names": ["diff-reader"],
        "release_versions": ["1.1.0", "1.0.0"],
        "size_bytes": 4096,
        "context_overhead_tokens": 128,
        "requires_account": false
    })
}

#[test]
fn registry_entry_validation_canonicalizes_and_refuses_accounts() {
    let parsed = parse_registry_entry(&registry().to_string()).unwrap();
    assert_eq!(parsed.release_versions, ["1.0.0", "1.1.0"]);
    assert!(!parsed.requires_account);
    for target in COMPATIBILITY_TARGET_ORDER {
        assert!(!target.as_str().is_empty());
    }
    let label = |value: &Value| {
        parse_registry_entry(&value.to_string())
            .unwrap_err()
            .label()
    };
    let mut value = registry();
    value["requires_account"] = json!(true);
    assert_eq!(label(&value), "extension_registry_account_required");
    let mut value = registry();
    value["surprise"] = json!(true);
    assert_eq!(label(&value), "extension_registry_unknown_key");
    let mut value = registry();
    value.as_object_mut().unwrap().remove("license");
    assert_eq!(label(&value), "extension_registry_missing_key");
    let mut value = registry();
    value["schema_version"] = json!(2);
    assert_eq!(label(&value), "extension_registry_schema");
    let mut value = registry();
    value["registry_source"] = json!("bad/source");
    assert_eq!(label(&value), "extension_registry_source");
    let mut value = registry();
    value["extension_id"] = json!("Bad Id");
    assert_eq!(label(&value), "extension_registry_id");
    let mut value = registry();
    value["version"] = json!("1.0");
    assert_eq!(label(&value), "extension_registry_version");
    let mut value = registry();
    value["type"] = json!("unknown_type");
    assert_eq!(label(&value), "extension_registry_type");
    let mut value = registry();
    value["name"] = json!("");
    assert_eq!(label(&value), "extension_registry_name");
    let mut value = registry();
    value["description"] = json!("bad\ndescription");
    assert_eq!(label(&value), "extension_registry_description");
    let mut value = registry();
    value["author"] = json!("bad author");
    assert_eq!(label(&value), "extension_registry_author");
    let mut value = registry();
    value["license"] = json!("apache 2");
    assert_eq!(label(&value), "extension_registry_license");
    let mut value = registry();
    value["trust_class"] = json!("unknown");
    assert_eq!(label(&value), "extension_registry_trust");
    let mut value = registry();
    value["dependencies"] = json!([{"id": "alpha-review", "version": "1.0.0"}]);
    assert_eq!(label(&value), "extension_registry_dependency");
    let mut value = registry();
    value["permissions"] = json!([{"kind": "root", "target": "src/**"}]);
    assert_eq!(label(&value), "extension_registry_permission");
    let mut value = registry();
    value["tool_names"] = json!(["diff-reader", "diff-reader"]);
    assert_eq!(label(&value), "extension_registry_tool");
    let mut value = registry();
    value["release_versions"] = json!(["1.1.0"]);
    assert_eq!(label(&value), "extension_registry_release");
    let mut value = registry();
    value["size_bytes"] = json!(40_000_000);
    assert_eq!(label(&value), "extension_registry_size_tokens");
    let mut value = registry();
    value["context_overhead_tokens"] = json!(200_000);
    assert_eq!(label(&value), "extension_registry_size_tokens");
}

fn sdk() -> Value {
    json!({
        "schema_version": 1,
        "sdk": "protocol",
        "protocol_version": "2026-12-extension-v1",
        "capabilities": [
            "scaffolding", "validation", "typed_schemas", "permission_declarations",
            "structured_logging", "mock_runtime", "testing", "packaging", "examples",
            "documentation"
        ],
        "package_name": "synapbench-extension-protocol",
        "python_core_required": false
    })
}

#[test]
fn sdk_descriptors_are_bounded_canonical_and_never_require_python_core() {
    let parsed = parse_sdk_descriptor(&sdk().to_string()).unwrap();
    assert_eq!(parsed.sdk, SdkKind::Protocol);
    assert_eq!(parsed.capabilities, SDK_CAPABILITY_ORDER);
    assert_eq!(SDK_KIND_ORDER.len(), 4);
    for kind in SDK_KIND_ORDER {
        assert_eq!(SdkKind::from_label(kind.as_str()), Some(kind));
    }
    let label = |value: &Value| {
        parse_sdk_descriptor(&value.to_string())
            .unwrap_err()
            .label()
    };
    let mut value = sdk();
    value["python_core_required"] = json!(true);
    assert_eq!(label(&value), "extension_sdk_core_dependency");
    let mut value = sdk();
    value["extra"] = json!(true);
    assert_eq!(label(&value), "extension_sdk_unknown_key");
    let mut value = sdk();
    value.as_object_mut().unwrap().remove("package_name");
    assert_eq!(label(&value), "extension_sdk_missing_key");
    let mut value = sdk();
    value["schema_version"] = json!(2);
    assert_eq!(label(&value), "extension_sdk_schema");
    let mut value = sdk();
    value["sdk"] = json!("swift");
    assert_eq!(label(&value), "extension_sdk_sdk");
    let mut value = sdk();
    value["protocol_version"] = json!("bad/protocol");
    assert_eq!(label(&value), "extension_sdk_protocol");
    let mut value = sdk();
    value["capabilities"] = json!([]);
    assert_eq!(label(&value), "extension_sdk_capability");
    let mut value = sdk();
    value["capabilities"] = json!(["scaffolding", "scaffolding"]);
    assert_eq!(label(&value), "extension_sdk_capability");
    let mut value = sdk();
    value["capabilities"] = json!(["unknown"]);
    assert_eq!(label(&value), "extension_sdk_capability");
    let mut value = sdk();
    value["package_name"] = json!("bad package/name");
    assert_eq!(label(&value), "extension_sdk_package");
}

#[test]
fn developer_mode_lists_are_bounded_unique_tokens() {
    let credentials = vec!["synthetic_api_key".to_string()];
    let providers = vec!["fixture-model".to_string()];
    assert!(validate_dev_session_lists(&credentials, &providers).is_ok());
    assert_eq!(
        validate_dev_session_lists(&["bad/name".to_string()], &providers)
            .unwrap_err()
            .label(),
        "extension_dev_credential"
    );
    assert_eq!(
        validate_dev_session_lists(&["dup".to_string(), "dup".to_string()], &providers)
            .unwrap_err()
            .label(),
        "extension_dev_credential"
    );
    assert_eq!(
        validate_dev_session_lists(&credentials, &["bad/provider".to_string()])
            .unwrap_err()
            .label(),
        "extension_dev_provider"
    );
    let many = vec!["cred".to_string(); 17];
    assert_eq!(
        validate_dev_session_lists(&many, &providers)
            .unwrap_err()
            .label(),
        "extension_dev_limit"
    );
}

fn telemetry_draft<'a>(project_id: &'a str) -> ExtensionTelemetryDraft<'a> {
    ExtensionTelemetryDraft {
        project_id,
        task_id: None,
        kind: "catalog",
        outcome: "ok",
        extension_id: Some("alpha-review"),
        version: Some("1.0.0"),
        item_count: 2,
        estimated_context_tokens: 120,
        label: "estimated",
        body_collected: false,
        external_requests_issued: 0,
    }
}

#[test]
fn telemetry_draft_boundary_and_summary_are_checked() {
    assert_eq!(EXTENSION_TELEMETRY_KIND_ORDER.len(), 13);
    assert_eq!(EXTENSION_TELEMETRY_OUTCOME_ORDER.len(), 7);
    assert_eq!(EXTENSION_TELEMETRY_LABEL_ORDER.len(), 3);
    let draft = telemetry_draft("project-alpha");
    assert!(validate_extension_telemetry_draft(&draft).is_ok());
    let label = |mutate: &dyn Fn(&mut ExtensionTelemetryDraft)| {
        let mut copy = draft;
        mutate(&mut copy);
        validate_extension_telemetry_draft(&copy)
            .unwrap_err()
            .label()
    };
    assert_eq!(label(&|d| d.kind = "unknown"), "extension_telemetry_kind");
    assert_eq!(
        label(&|d| d.outcome = "unknown"),
        "extension_telemetry_outcome"
    );
    assert_eq!(
        label(&|d| d.extension_id = None),
        "extension_telemetry_identity"
    );
    assert_eq!(
        label(&|d| d.version = Some("1.0")),
        "extension_telemetry_identity"
    );
    assert_eq!(
        label(&|d| d.item_count = 1_000_001),
        "extension_telemetry_limit"
    );
    assert_eq!(
        label(&|d| d.estimated_context_tokens = 100_001),
        "extension_telemetry_limit"
    );
    assert_eq!(label(&|d| d.label = "guessed"), "extension_telemetry_label");
    assert_eq!(
        label(&|d| d.body_collected = true),
        "extension_telemetry_body"
    );
    assert_eq!(
        label(&|d| d.external_requests_issued = 1),
        "extension_telemetry_external"
    );
    assert_eq!(
        label(&|d| d.task_id = Some("bad task")),
        "extension_telemetry_input"
    );
    assert_eq!(label(&|d| d.project_id = ""), "extension_telemetry_input");
    assert_eq!(
        label(&|d| d.project_id = "global"),
        "extension_telemetry_input"
    );
    assert_eq!(
        label(&|d| d.project_id = "bad project"),
        "extension_telemetry_input"
    );
    let mut failed_summary = ExtensionTelemetrySummary::empty();
    let before = failed_summary.clone();
    assert_eq!(
        failed_summary
            .add_row("catalog", "ok", "bogus", 2, 120)
            .unwrap_err()
            .label(),
        "extension_telemetry_payload"
    );
    assert_eq!(failed_summary, before);
    assert_eq!(
        failed_summary
            .add_row("bogus", "ok", "estimated", 2, 120)
            .unwrap_err()
            .label(),
        "extension_telemetry_payload"
    );
    assert_eq!(failed_summary, before);
    assert_eq!(
        failed_summary
            .add_row("catalog", "bogus", "estimated", 2, 120)
            .unwrap_err()
            .label(),
        "extension_telemetry_payload"
    );
    assert_eq!(failed_summary, before);
    let mut summary = ExtensionTelemetrySummary::empty();
    summary
        .add_row("catalog", "ok", "estimated", 2, 120)
        .unwrap();
    summary
        .add_row("load", "refused", "measured", 0, 0)
        .unwrap();
    assert_eq!(summary.observation_count, 2);
    assert_eq!(summary.item_count_total, 2);
    assert_eq!(summary.estimated_context_tokens_total, 120);
    assert_eq!(
        summary.kind_counts,
        EXTENSION_TELEMETRY_KIND_ORDER
            .iter()
            .map(|kind| (
                kind.to_string(),
                if *kind == "catalog" || *kind == "load" {
                    1
                } else {
                    0
                }
            ))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        summary.outcome_counts.iter().map(|(_, c)| *c).sum::<u64>(),
        2
    );
    assert_eq!(summary.label_counts.iter().map(|(_, c)| *c).sum::<u64>(), 2);
    let status = extension_telemetry_status();
    assert!(!status.default_enabled);
    assert!(!status.collects_bodies);
    assert!(!status.stores_raw_output);
    assert!(!status.background_collection);
    assert_eq!(status.external_requests_issued, 0);
    assert_eq!(status.kinds.len(), 13);
}
