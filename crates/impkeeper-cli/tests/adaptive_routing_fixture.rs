use std::path::PathBuf;
use std::process::Command;

use impkeeper_core::adaptive_routing::{
    ADAPTIVE_ROUTING_RECORD_LABEL, AdaptiveRouteRecommendation,
};
use impkeeper_security::scanner::SecretScanner;
use serde_json::Value;

const CANARY: &str = "fixture-adaptive-routing-canary-wp11";

const RECORDS: [&str; 18] = [
    "simple",
    "complex",
    "pinned",
    "pinned_control",
    "local_only",
    "local_only_control",
    "no_candidate",
    "no_candidate_control",
    "consent_refused",
    "consent_allowed",
    "disclosure_refused",
    "disclosure_allowed",
    "budget_refused",
    "budget_allowed",
    "quota_refused",
    "quota_allowed",
    "cold_start",
    "cold_start_reversed",
];

fn fixture() -> (Value, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .arg("adaptive-routing-fixture")
        .output()
        .expect("run adaptive-routing-fixture");
    assert!(
        output.status.success(),
        "fixture failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).expect("utf8");
    assert_eq!(text.lines().count(), 1, "fixture prints one JSON line");
    (serde_json::from_str(&text).expect("fixture json"), text)
}

fn record<'a>(document: &'a Value, name: &str) -> &'a Value {
    document
        .get(name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn models(value: &Value, key: &str) -> Vec<String> {
    value[key]
        .as_array()
        .expect("array")
        .iter()
        .map(|entry| entry["model"].as_str().expect("model").to_string())
        .collect()
}

fn reasons(value: &Value, model: &str) -> Vec<String> {
    value["excluded"]
        .as_array()
        .expect("array")
        .iter()
        .find(|entry| entry["model"] == model)
        .unwrap_or_else(|| panic!("missing excluded {model}"))["reasons"]
        .as_array()
        .expect("reasons")
        .iter()
        .map(|reason| reason.as_str().expect("reason").to_string())
        .collect()
}

#[test]
fn fixture_emits_validated_simple_and_complex_rule_rankings() {
    let (document, _) = fixture();
    assert_eq!(document["contract_version"], 1);
    assert_eq!(document["rule_baseline_version"], 1);
    for name in RECORDS {
        let value = record(&document, name);
        let parsed = AdaptiveRouteRecommendation::parse_json(&value.to_string())
            .unwrap_or_else(|label| panic!("{name} record refused with {label}"));
        assert_eq!(
            parsed.basis,
            impkeeper_core::adaptive_routing::RoutingBasis::RuleBased
        );
        assert_eq!(
            parsed.evidence_class,
            impkeeper_core::performance_registry::EvidenceClass::Unknown
        );
    }

    // Simple workload: automatic prefers higher quality, then lower cost.
    let simple = record(&document, "simple");
    assert_eq!(simple["outcome"], "recommended");
    assert_eq!(
        models(simple, "ranked"),
        vec!["model-b", "model-c", "model-a"]
    );
    assert_eq!(simple["recommended"]["model"], "model-b");
    assert_eq!(models(simple, "excluded"), vec!["model-d", "model-e"]);
    assert_eq!(reasons(simple, "model-d"), vec!["consent_required"]);
    assert_eq!(reasons(simple, "model-e"), vec!["budget_insufficient"]);

    // Complex workload: tools, structured output and context are hard filters.
    let complex = record(&document, "complex");
    assert_eq!(complex["outcome"], "recommended");
    assert_eq!(models(complex, "ranked"), vec!["model-big", "model-mid"]);
    assert_eq!(complex["ranked"][1]["capacity_order"], "subscription");
    assert_eq!(
        models(complex, "excluded"),
        vec![
            "model-nostruct",
            "model-notools",
            "model-privacy",
            "model-small",
            "model-quota"
        ]
    );
    assert_eq!(
        reasons(complex, "model-nostruct"),
        vec!["capability_structured"]
    );
    assert_eq!(reasons(complex, "model-notools"), vec!["capability_tools"]);
    assert_eq!(
        reasons(complex, "model-privacy"),
        vec!["disclosure_not_allowed"]
    );
    assert_eq!(reasons(complex, "model-small"), vec!["context_too_small"]);
    assert_eq!(reasons(complex, "model-quota"), vec!["quota_exhausted"]);
}

#[test]
fn fixture_proves_pins_privacy_and_no_candidate_are_never_overridden() {
    let (document, _) = fixture();

    // Pin: only the pinned route is ranked; the control without the pin ranks
    // the higher-quality route first.
    let pinned = record(&document, "pinned");
    assert_eq!(models(pinned, "ranked"), vec!["model-mid"]);
    assert_eq!(pinned["recommended"]["model"], "model-mid");
    assert_eq!(reasons(pinned, "model-big"), vec!["pinned_mismatch"]);
    let control = record(&document, "pinned_control");
    assert_eq!(control["ranked"][0]["model"], "model-big");
    assert!(models(control, "ranked").contains(&"model-mid".to_string()));

    // Privacy: local_only excludes every external route; the control ranks.
    let local_only = record(&document, "local_only");
    assert_eq!(local_only["outcome"], "no_candidate");
    assert!(local_only["recommended"].is_null());
    assert!(local_only["ranked"].as_array().expect("array").is_empty());
    assert_eq!(local_only["excluded"].as_array().expect("array").len(), 5);
    for entry in local_only["excluded"].as_array().expect("array") {
        let reasons: Vec<&str> = entry["reasons"]
            .as_array()
            .expect("reasons")
            .iter()
            .map(|reason| reason.as_str().expect("reason"))
            .collect();
        assert_eq!(reasons[0], "policy_local_only");
    }
    assert_eq!(reasons(local_only, "model-a"), vec!["policy_local_only"]);
    let control = record(&document, "local_only_control");
    assert_eq!(control["outcome"], "recommended");
    assert_eq!(control["ranked"][0]["model"], "model-b");

    // No candidate: safe result with every route excluded and no default route.
    let none = record(&document, "no_candidate");
    assert_eq!(none["outcome"], "no_candidate");
    assert!(none["recommended"].is_null());
    assert!(none["ranked"].as_array().expect("array").is_empty());
    let excluded = none["excluded"].as_array().expect("array");
    assert_eq!(excluded.len(), 5);
    assert!(
        excluded
            .iter()
            .all(|entry| !entry["reasons"].as_array().expect("reasons").is_empty())
    );
    let control = record(&document, "no_candidate_control");
    assert_eq!(control["outcome"], "recommended");
    assert_eq!(control["ranked"][0]["model"], "model-b");
}

#[test]
fn fixture_proves_consent_disclosure_budget_and_quota_allowing_values_rank() {
    let (document, _) = fixture();
    for (refused, allowed, reason) in [
        ("consent_refused", "consent_allowed", "consent_required"),
        (
            "disclosure_refused",
            "disclosure_allowed",
            "disclosure_not_allowed",
        ),
        ("budget_refused", "budget_allowed", "budget_insufficient"),
        ("quota_refused", "quota_allowed", "quota_exhausted"),
    ] {
        let refused_record = record(&document, refused);
        assert_eq!(refused_record["outcome"], "no_candidate", "{refused}");
        assert!(refused_record["recommended"].is_null(), "{refused}");
        assert!(
            refused_record["ranked"]
                .as_array()
                .expect("array")
                .is_empty(),
            "{refused}"
        );
        let excluded = refused_record["excluded"].as_array().expect("array");
        assert_eq!(excluded.len(), 1, "{refused}");
        let model = excluded[0]["model"].as_str().expect("model");
        assert_eq!(excluded[0]["route_class"], "official", "{refused}");
        assert_eq!(reasons(refused_record, model), vec![reason], "{refused}");
        let allowed_record = record(&document, allowed);
        assert_eq!(allowed_record["outcome"], "recommended", "{allowed}");
        assert_eq!(allowed_record["recommended"]["model"], model, "{allowed}");
        assert_eq!(models(allowed_record, "ranked"), vec![model.to_string()]);
        assert!(
            allowed_record["excluded"]
                .as_array()
                .expect("array")
                .is_empty(),
            "{allowed}"
        );
    }
}

#[test]
fn fixture_proves_cold_start_and_input_order_determinism() {
    let (document, _) = fixture();
    let cold_start = record(&document, "cold_start");
    assert_eq!(
        models(cold_start, "ranked"),
        vec!["subscription", "local-capacity", "paid-api"]
    );
    // The capacity order conflicts with identity order here: the paid route
    // (anthropic) sorts before the local route (ollama_local) and the
    // subscription route (openai) by identity, so a missing capacity tier
    // would change this ranking.
    let providers: Vec<&str> = cold_start["ranked"]
        .as_array()
        .expect("array")
        .iter()
        .map(|entry| entry["provider"].as_str().expect("provider"))
        .collect();
    assert_eq!(providers, vec!["openai", "ollama_local", "anthropic"]);
    let orders: Vec<String> = cold_start["ranked"]
        .as_array()
        .expect("array")
        .iter()
        .map(|entry| entry["capacity_order"].as_str().expect("order").to_string())
        .collect();
    assert_eq!(orders, vec!["subscription", "local", "paid_api"]);
    assert_eq!(cold_start, record(&document, "cold_start_reversed"));
}

#[test]
fn printed_bytes_carry_no_canary_and_an_injected_note_fails_closed() {
    let (document, text) = fixture();
    let scanner = SecretScanner::new([CANARY]).expect("scanner");
    assert!(
        !scanner.scan_bytes(text.as_bytes()),
        "canary leaked into output"
    );
    // Positive control: the scanner does find the canary when it is present.
    assert!(scanner.scan_bytes(format!("note {CANARY}").as_bytes()));

    // The record refuses a smuggled note key carrying the canary.
    let mut smuggled = record(&document, "simple").clone();
    smuggled
        .as_object_mut()
        .expect("object")
        .insert("note".to_string(), serde_json::json!(CANARY));
    assert_eq!(
        AdaptiveRouteRecommendation::parse_json(&smuggled.to_string()),
        Err(ADAPTIVE_ROUTING_RECORD_LABEL)
    );
}

#[test]
fn ranking_module_contains_no_provider_network_clock_or_database_symbol() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sources = [
        "crates/impkeeper-core/src/adaptive_routing.rs",
        "crates/impkeeper-providers/src/adaptive_router.rs",
        "crates/impkeeper-cli/src/adaptive_routing_fixture.rs",
    ];
    let forbidden = [
        "transport",
        "providerclient",
        "std::net",
        "tcpstream",
        "reqwest",
        "rusqlite",
        "systemtime",
        "instant::now",
        "thread::sleep",
        "database",
    ];
    for relative in sources {
        let text = std::fs::read_to_string(root.join(relative)).expect("read source");
        // Comments are stripped and the scan is case-insensitive so the
        // denylist cannot be bypassed by casing and does not match prose.
        let code = text
            .split("#[cfg(test)]")
            .next()
            .unwrap_or(&text)
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
            .to_ascii_lowercase();
        for token in forbidden {
            assert!(
                !code.contains(token),
                "{relative} contains forbidden symbol {token}"
            );
        }
    }
}
