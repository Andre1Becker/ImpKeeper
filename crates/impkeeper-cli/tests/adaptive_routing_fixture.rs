use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use impkeeper_core::adaptive_routing::{
    ADAPTIVE_EMPIRICAL_REPORT_LABEL, ADAPTIVE_ESCALATION_DECISION_LABEL,
    ADAPTIVE_MATCHED_COMPARISON_LABEL, ADAPTIVE_ROUTING_RECORD_LABEL,
    ADAPTIVE_TASK_RECOMMENDATION_LABEL, AdaptiveRouteRecommendation, EmpiricalRankingReport,
    EscalationEffortDecision, MatchedComparison, TaskAdvisoryRecommendation,
};
use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_providers::adaptive_recommendation::{
    ManualSelection, RecommendationRequest, preview_task_recommendation,
};
use impkeeper_providers::contract::{Effort, ProviderKind, RouteClass};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use impkeeper_security::scanner::SecretScanner;
use impkeeper_storage::Database;
use serde_json::Value;

const CANARY: &str = "fixture-adaptive-routing-canary-wp11";

const RECORDS: [&str; 27] = [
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
    "empirical_history_established",
    "empirical_sparse",
    "empirical_stale",
    "empirical_stale_control",
    "empirical_stored_stale",
    "empirical_cold_start",
    "empirical_disabled",
    "empirical_consent_refused",
    "empirical_consent_allowed",
];

const REPORTS: [&str; 5] = [
    "empirical_history_established_report",
    "empirical_sparse_report",
    "empirical_developing_report",
    "empirical_stale_report",
    "empirical_cold_start_report",
];

const COMPARISONS: [&str; 3] = ["matched_win", "matched_lose", "matched_insufficient"];

const ESCALATIONS: [&str; 4] = [
    "escalation_failed_check",
    "escalation_routine",
    "escalation_missing_capability",
    "escalation_keep",
];

const RECOMMENDATIONS: [&str; 5] = [
    "recommendation_preview_history",
    "recommendation_manual_wins",
    "recommendation_pinned",
    "recommendation_rule_baseline_unknown_estimate",
    "recommendation_no_candidate",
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
    assert_eq!(document["contract_version"], 3);
    assert_eq!(document["rule_baseline_version"], 1);
    assert_eq!(document["empirical_version"], 1);
    assert_eq!(document["recommendation_version"], 1);
    for name in RECORDS {
        let value = record(&document, name);
        AdaptiveRouteRecommendation::parse_json(&value.to_string())
            .unwrap_or_else(|label| panic!("{name} record refused with {label}"));
    }
    for name in &RECORDS[..18] {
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
    for name in REPORTS {
        let value = record(&document, name);
        EmpiricalRankingReport::parse_json(&value.to_string())
            .unwrap_or_else(|label| panic!("{name} report refused with {label}"));
    }
    for name in COMPARISONS {
        let value = record(&document, name);
        MatchedComparison::parse_json(&value.to_string())
            .unwrap_or_else(|label| panic!("{name} comparison refused with {label}"));
    }
    for name in ESCALATIONS {
        let value = record(&document, name);
        EscalationEffortDecision::parse_json(&value.to_string())
            .unwrap_or_else(|label| panic!("{name} decision refused with {label}"));
    }
    for name in RECOMMENDATIONS {
        let value = record(&document, name);
        TaskAdvisoryRecommendation::parse_json(&value.to_string())
            .unwrap_or_else(|label| panic!("{name} recommendation refused with {label}"));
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
fn fixture_proves_empirical_evidence_classes_sparse_stale_and_cold_start() {
    let (document, _) = fixture();
    let rules = record(&document, "simple");
    let established = record(&document, "empirical_history_established");
    assert_eq!(established["basis"], "mixed");
    assert_eq!(established["evidence_class"], "established");
    assert_eq!(
        models(established, "ranked"),
        vec!["model-c", "model-b", "model-a"]
    );
    assert_eq!(
        models(rules, "ranked"),
        vec!["model-b", "model-c", "model-a"]
    );
    let report = record(&document, "empirical_history_established_report");
    assert_eq!(report["strategy"], "applied");
    assert_eq!(report["evidence_class"], "established");
    assert_eq!(report["strategy_enabled"], true);
    let routes = report["routes"].as_array().expect("routes");
    assert_eq!(routes.len(), 3);
    let model_c = routes
        .iter()
        .find(|entry| entry["model"] == "model-c")
        .expect("model-c entry");
    assert_eq!(model_c["used"], true);
    assert_eq!(model_c["samples"], 30);
    assert_eq!(model_c["calibration"], "calibrated");
    assert!(model_c["success_rate_percent"].is_u64());
    assert!(model_c["success_rate_lower_percent"].is_u64());
    assert!(model_c["success_rate_upper_percent"].is_u64());
    let model_a = routes
        .iter()
        .find(|entry| entry["model"] == "model-a")
        .expect("model-a entry");
    assert_eq!(model_a["used"], false);
    assert_eq!(model_a["samples"], 0);
    assert!(
        model_a["success_rate_percent"].is_null(),
        "unknown stays null, never 0"
    );
    assert!(model_a["success_rate_lower_percent"].is_null());
    assert_eq!(model_a["evidence_class"], "unknown");

    let sparse = record(&document, "empirical_sparse");
    assert_eq!(sparse["basis"], "rule_based");
    assert_eq!(sparse["evidence_class"], "preliminary");
    assert_eq!(models(sparse, "ranked"), models(rules, "ranked"));
    let sparse_report = record(&document, "empirical_sparse_report");
    assert_eq!(sparse_report["strategy"], "fallback_sparse");
    assert_eq!(sparse_report["evidence_class"], "preliminary");

    // A developing-only usable record applies the empirical strategy.
    let developing = record(&document, "empirical_developing");
    assert_eq!(developing["basis"], "mixed");
    assert_eq!(developing["evidence_class"], "developing");
    assert_eq!(
        models(developing, "ranked"),
        vec!["model-c", "model-b", "model-a"]
    );
    let developing_report = record(&document, "empirical_developing_report");
    assert_eq!(developing_report["strategy"], "applied");
    assert_eq!(developing_report["evidence_class"], "developing");
    let developing_entry = developing_report["routes"]
        .as_array()
        .expect("routes")
        .iter()
        .find(|entry| entry["model"] == "model-c")
        .expect("model-c entry");
    assert_eq!(developing_entry["used"], true);
    assert_eq!(developing_entry["samples"], 10);
    assert_eq!(developing_entry["evidence_class"], "developing");

    let stale = record(&document, "empirical_stale");
    assert_eq!(stale["basis"], "rule_based");
    assert_eq!(stale["evidence_class"], "stale");
    assert_eq!(models(stale, "ranked"), models(rules, "ranked"));
    // The stale report names the stale class and never marks an entry used.
    let stale_report = record(&document, "empirical_stale_report");
    assert_eq!(stale_report["strategy"], "fallback_stale");
    assert_eq!(stale_report["evidence_class"], "stale");
    let stale_routes = stale_report["routes"].as_array().expect("routes");
    assert_eq!(stale_routes.len(), 3);
    assert!(stale_routes.iter().all(|entry| entry["used"] == false));
    let stale_entry = stale_routes
        .iter()
        .find(|entry| entry["model"] == "model-c")
        .expect("model-c entry");
    assert_eq!(stale_entry["samples"], 30);
    assert_eq!(stale_entry["evidence_class"], "stale");
    let stored_stale = record(&document, "empirical_stored_stale");
    assert_eq!(stored_stale["evidence_class"], "stale");
    assert_eq!(models(stored_stale, "ranked"), models(rules, "ranked"));
    let control = record(&document, "empirical_stale_control");
    assert_eq!(
        models(control, "ranked"),
        vec!["model-c", "model-b", "model-a"]
    );
    assert_eq!(control["evidence_class"], "established");

    let cold = record(&document, "empirical_cold_start");
    assert_eq!(cold["basis"], "rule_based");
    assert_eq!(cold["evidence_class"], "unknown");
    assert_eq!(models(cold, "ranked"), models(rules, "ranked"));
    assert_eq!(cold["recommended"], rules["recommended"]);
    // The cold-start report reports no history and never marks an entry used.
    let cold_report = record(&document, "empirical_cold_start_report");
    assert_eq!(cold_report["strategy"], "fallback_no_history");
    assert_eq!(cold_report["evidence_class"], "unknown");
    let cold_routes = cold_report["routes"].as_array().expect("routes");
    assert_eq!(cold_routes.len(), 3);
    assert!(cold_routes.iter().all(|entry| entry["used"] == false));
    assert!(
        cold_routes
            .iter()
            .all(|entry| entry["evidence_class"] == "unknown" && entry["samples"] == 0)
    );

    // A strong established score never overrides consent; the allowing value ranks.
    let refused = record(&document, "empirical_consent_refused");
    assert_eq!(refused["outcome"], "no_candidate");
    assert!(refused["recommended"].is_null());
    assert!(refused["ranked"].as_array().expect("ranked").is_empty());
    assert_eq!(reasons(refused, "model-c"), vec!["consent_required"]);
    let allowed = record(&document, "empirical_consent_allowed");
    assert_eq!(allowed["outcome"], "recommended");
    assert_eq!(allowed["recommended"]["model"], "model-c");
    assert_eq!(allowed["basis"], "history_based");
    assert_eq!(allowed["evidence_class"], "established");
}

#[test]
fn fixture_proves_matched_comparison_disables_a_loser_and_enables_a_winner() {
    let (document, _) = fixture();
    let win = record(&document, "matched_win");
    assert_eq!(win["verdict"], "empirical_better");
    assert_eq!(win["empirical_strategy"], "enabled");
    assert_eq!(win["workload_class"], "workflow:coding");
    assert_eq!(win["cold_starts"], 1);
    assert_eq!(win["rules_successes"], 4);
    assert_eq!(win["empirical_successes"], 5);
    let lose = record(&document, "matched_lose");
    assert_eq!(lose["verdict"], "rules_better");
    assert_eq!(lose["empirical_strategy"], "disabled_losing_rules");
    assert_eq!(lose["workload_class"], "workflow:research");
    let insufficient = record(&document, "matched_insufficient");
    assert_eq!(insufficient["verdict"], "insufficient");
    assert_eq!(insufficient["empirical_strategy"], "rules_baseline");
    assert_ne!(win["workload_class"], lose["workload_class"]);

    let rules = record(&document, "simple");
    let disabled = record(&document, "empirical_disabled");
    assert_eq!(disabled["basis"], "rule_based");
    assert_eq!(disabled["evidence_class"], "established");
    assert_eq!(models(disabled, "ranked"), models(rules, "ranked"));
    let control = record(&document, "empirical_disabled_control");
    assert_eq!(control["basis"], "mixed");
    assert_eq!(control["evidence_class"], "established");
    assert_eq!(
        models(control, "ranked"),
        vec!["model-c", "model-b", "model-a"]
    );
}

#[test]
fn fixture_proves_escalation_and_effort_decisions_record_their_basis() {
    let (document, _) = fixture();
    let failed = record(&document, "escalation_failed_check");
    assert_eq!(failed["action"], "escalate");
    assert_eq!(failed["basis"], "rule_based");
    assert_eq!(failed["triggers"], serde_json::json!(["failed_check"]));
    assert_eq!(failed["next_effort"], "high");
    assert_eq!(failed["pin_preserved"], true);
    assert_eq!(failed["handover_cost_charged"], true);
    assert_eq!(failed["continuity_risk"], "high");
    let routine = record(&document, "escalation_routine");
    assert_eq!(routine["action"], "reduce_effort");
    assert_eq!(routine["next_effort"], "medium");
    assert_eq!(routine["continuity_risk"], "low");
    let missing = record(&document, "escalation_missing_capability");
    assert_eq!(missing["action"], "escalate");
    assert_eq!(missing["next_effort"], "medium");
    assert_eq!(missing["continuity_risk"], "medium");
    let keep = record(&document, "escalation_keep");
    assert_eq!(keep["action"], "keep");
    assert_eq!(keep["effort_changed"], false);
}

#[test]
fn fixture_records_fail_closed_on_tampering_and_smuggled_notes() {
    let (document, _) = fixture();
    let mut report = record(&document, "empirical_history_established_report").clone();
    report
        .as_object_mut()
        .expect("object")
        .insert("note".to_string(), serde_json::json!(CANARY));
    assert_eq!(
        EmpiricalRankingReport::parse_json(&report.to_string()),
        Err(ADAPTIVE_EMPIRICAL_REPORT_LABEL)
    );
    let mut zero_as_known = record(&document, "empirical_history_established_report").clone();
    let routes = zero_as_known["routes"].as_array_mut().expect("routes");
    let unknown_entry = routes
        .iter_mut()
        .find(|entry| entry["samples"] == 0)
        .expect("zero-sample entry");
    unknown_entry["success_rate_percent"] = serde_json::json!(0);
    assert_eq!(
        EmpiricalRankingReport::parse_json(&zero_as_known.to_string()),
        Err(ADAPTIVE_EMPIRICAL_REPORT_LABEL)
    );
    let mut decision = record(&document, "escalation_failed_check").clone();
    decision["pin_preserved"] = serde_json::json!(false);
    assert_eq!(
        EscalationEffortDecision::parse_json(&decision.to_string()),
        Err(ADAPTIVE_ESCALATION_DECISION_LABEL)
    );
    let mut comparison = record(&document, "matched_win").clone();
    comparison["verdict"] = serde_json::json!("rules_better");
    assert_eq!(
        MatchedComparison::parse_json(&comparison.to_string()),
        Err(ADAPTIVE_MATCHED_COMPARISON_LABEL)
    );
    let mut recommendation = record(&document, "recommendation_preview_history").clone();
    recommendation
        .as_object_mut()
        .expect("object")
        .insert("note".to_string(), serde_json::json!(CANARY));
    assert_eq!(
        TaskAdvisoryRecommendation::parse_json(&recommendation.to_string()),
        Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
    );
    let mut score = record(&document, "recommendation_preview_history").clone();
    score
        .as_object_mut()
        .expect("object")
        .insert("score".to_string(), serde_json::json!(10));
    assert_eq!(
        TaskAdvisoryRecommendation::parse_json(&score.to_string()),
        Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
    );
}

#[test]
fn fixture_proves_per_task_recommendation_is_advisory_and_manual_selection_wins() {
    let (document, _) = fixture();
    let preview = record(&document, "recommendation_preview_history");
    assert_eq!(preview["contract_version"], 3);
    assert_eq!(preview["recommendation_version"], 1);
    assert_eq!(preview["task_id"], "task-preview-1");
    assert_eq!(preview["workload_class"], "workflow:coding");
    assert_eq!(preview["basis"], "mixed");
    assert_eq!(preview["evidence_class"], "established");
    assert_eq!(preview["outcome"], "recommended");
    assert_eq!(preview["selection_source"], "recommendation");
    assert_eq!(preview["manual_selection_wins"], true);
    assert!(preview["manual_selection"].is_null());
    assert_eq!(preview["recommended"]["model"], "model-c");
    assert_eq!(preview["recommended"]["effort"], "medium");
    assert_eq!(preview["recommended"]["reason"], "history_evidence");
    assert_eq!(
        preview["recommended"]["effort_rationale"],
        "configured_route_effort"
    );
    assert_eq!(models(preview, "alternates"), vec!["model-b", "model-a"]);
    assert_eq!(preview["alternates"][0]["rank"], 2);
    assert_eq!(preview["alternates"][1]["rank"], 3);
    assert_eq!(models(preview, "excluded"), vec!["model-d", "model-e"]);
    assert_eq!(reasons(preview, "model-d"), vec!["consent_required"]);
    assert_eq!(reasons(preview, "model-e"), vec!["budget_insufficient"]);
    assert_eq!(preview["estimated_cost_micros"], 450);
    assert_eq!(preview["estimated_tokens"], 12_000);
    assert_eq!(preview["estimate_evidence_class"], "preliminary");
    // No numeric score, star rating or note field exists (Round 24 Q290).
    let keys: Vec<&str> = preview
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    for forbidden in ["score", "stars", "rating", "note"] {
        assert!(!keys.contains(&forbidden), "{forbidden}");
    }

    // A manual selection wins while the advisory pick stays the history-based
    // model-c; the control and the manual record differ only in the source and
    // the echoed selection, so removing those two fields makes them identical.
    let manual = record(&document, "recommendation_manual_wins");
    assert_eq!(manual["selection_source"], "manual_selection");
    assert_eq!(manual["manual_selection_wins"], true);
    assert_eq!(manual["recommended"]["model"], "model-c");
    assert_eq!(manual["manual_selection"]["provider"], "anthropic");
    assert_eq!(manual["manual_selection"]["model"], "model-b");
    assert_eq!(manual["manual_selection"]["effort"], "high");
    let mut control = preview.clone();
    let mut with_manual = manual.clone();
    for value in [&mut control, &mut with_manual] {
        let object = value.as_object_mut().expect("object");
        object.remove("selection_source");
        object.remove("manual_selection");
    }
    assert_eq!(with_manual, control);

    // The pinned route wins over a higher-quality route; no alternates.
    let pinned = record(&document, "recommendation_pinned");
    assert_eq!(pinned["selection_source"], "pinned");
    assert_eq!(pinned["recommended"]["model"], "model-mid");
    assert_eq!(pinned["recommended"]["reason"], "pinned_route");
    assert!(
        pinned["alternates"]
            .as_array()
            .expect("alternates")
            .is_empty()
    );
    assert_eq!(reasons(pinned, "model-big"), vec!["pinned_mismatch"]);

    // Rule baseline with an unknown estimate keeps nulls, never 0.
    let rule = record(&document, "recommendation_rule_baseline_unknown_estimate");
    assert_eq!(rule["basis"], "rule_based");
    assert_eq!(rule["evidence_class"], "unknown");
    assert_eq!(rule["recommended"]["model"], "model-b");
    assert_eq!(rule["recommended"]["reason"], "rule_automatic_preference");
    assert_eq!(rule["selection_source"], "recommendation");
    assert!(rule["estimated_cost_micros"].is_null());
    assert!(rule["estimated_tokens"].is_null());
    assert_eq!(rule["estimate_evidence_class"], "unknown");
    assert_eq!(models(rule, "alternates"), vec!["model-c", "model-a"]);
    assert_eq!(models(rule, "excluded"), vec!["model-d", "model-e"]);

    // No-candidate: safe record, no default route, no manual selection.
    let none = record(&document, "recommendation_no_candidate");
    assert_eq!(none["outcome"], "no_candidate");
    assert!(none["recommended"].is_null());
    assert!(
        none["alternates"]
            .as_array()
            .expect("alternates")
            .is_empty()
    );
    assert!(none["manual_selection"].is_null());
    assert_eq!(none["selection_source"], "none");
    assert_eq!(none["manual_selection_wins"], true);
    assert_eq!(none["basis"], "rule_based");
    assert_eq!(none["evidence_class"], "unknown");
    assert!(none["estimated_cost_micros"].is_null());
    assert!(none["estimated_tokens"].is_null());
    assert_eq!(none["estimate_evidence_class"], "unknown");
    assert_eq!(none["excluded"].as_array().expect("excluded").len(), 5);
}

fn preview_candidate() -> RouteCandidate {
    RouteCandidate {
        provider: ProviderKind::OpenAi,
        account_id: "acct-a".into(),
        model: "model-a".into(),
        model_version: "v1".into(),
        effort: Some(Effort::Medium),
        route_class: RouteClass::Official,
        experimental_opted_in: false,
        external: true,
        consented: true,
        manual_selected: false,
        supports_tools: true,
        supports_structured: true,
        context_tokens: 200_000,
        quality_tier: 4,
        subscription: false,
        available: true,
        breaker_open: false,
        persistent_fault: false,
        quota: QuotaState::reported(100, 0, None),
        cost_micros: 300,
        fallback_billed: false,
        disclosure_refused: false,
    }
}

fn table_row_counts(path: &std::path::Path) -> Vec<(String, i64)> {
    let connection = rusqlite::Connection::open(path).expect("open fixture db");
    let names: Vec<String> = {
        let mut statement = connection
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )
            .expect("tables");
        statement
            .query_map([], |row| row.get(0))
            .expect("rows")
            .map(|row| row.expect("name"))
            .collect()
    };
    names
        .into_iter()
        .map(|name| {
            let count: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM \"{name}\""), [], |row| {
                    row.get(0)
                })
                .expect("count");
            (name, count)
        })
        .collect()
}

#[test]
fn preview_sends_no_provider_request_and_writes_no_row() {
    // A loopback listener that would record any connection made by a provider
    // client; the preview and fixture must never open one.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    listener.set_nonblocking(true).expect("nonblocking");
    let (connections, seen) = mpsc::channel();
    thread::spawn(move || {
        loop {
            match listener.accept() {
                Ok((_stream, _)) => {
                    if connections.send(()).is_err() {
                        break;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    // A migrated fixture database with one real task row: the preview creates
    // no task, lease or grant and writes no row anywhere.
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("preview.sqlite");
    let clock = FixedClock::new(1_767_225_600);
    let mut random = DeterministicRandom::new(11);
    let mut db = Database::open_migrated(&db_path, &clock, &mut random).expect("open db");
    db.create_task("project-a", "task-1", &clock, &Redactor::empty())
        .expect("seed task");
    drop(db);
    let before = table_row_counts(&db_path);
    assert!(
        before
            .iter()
            .any(|(name, count)| name == "tasks" && *count == 1),
        "fixture database has a task row"
    );

    let (_document, text) = fixture();
    let record = preview_task_recommendation(RecommendationRequest {
        task_id: "task-preview-zero-effect",
        candidates: &[preview_candidate()],
        requirements: &RouteRequirements::default(),
        workload_class: None,
        history: None,
        captured_at: 1_000,
        strategy_enabled: true,
        estimate: None,
        manual_selection: None,
    })
    .expect("recommendation");
    assert_eq!(
        record.selection_source,
        impkeeper_core::adaptive_routing::SelectionSource::Recommendation
    );
    assert!(!text.is_empty());
    let after = table_row_counts(&db_path);
    assert_eq!(after, before, "preview wrote a row");

    // Zero provider connections while the fixture and the preview ran.
    assert!(
        seen.recv_timeout(Duration::from_millis(200)).is_err(),
        "preview opened a provider connection"
    );
    // Positive control: the listener does record a connection when one is made.
    let _stream = TcpStream::connect(addr).expect("control connect");
    seen.recv_timeout(Duration::from_secs(2))
        .expect("loopback listener records the positive control");
}

#[test]
fn manual_selection_never_bypasses_a_hard_exclusion() {
    let mut candidate = preview_candidate();
    candidate.consented = false;
    let manual = ManualSelection {
        provider: ProviderKind::OpenAi,
        model: "model-a".into(),
        effort: None,
    };
    assert_eq!(
        preview_task_recommendation(RecommendationRequest {
            task_id: "task-1",
            candidates: &[candidate.clone()],
            requirements: &RouteRequirements::default(),
            workload_class: None,
            history: None,
            captured_at: 1_000,
            strategy_enabled: true,
            estimate: None,
            manual_selection: Some(&manual),
        }),
        Err(ADAPTIVE_TASK_RECOMMENDATION_LABEL)
    );
    // Positive control: the same route with consent ranks and the selection wins.
    candidate.consented = true;
    let record = preview_task_recommendation(RecommendationRequest {
        task_id: "task-1",
        candidates: &[candidate],
        requirements: &RouteRequirements::default(),
        workload_class: None,
        history: None,
        captured_at: 1_000,
        strategy_enabled: true,
        estimate: None,
        manual_selection: Some(&manual),
    })
    .expect("recommendation");
    assert_eq!(
        record.selection_source,
        impkeeper_core::adaptive_routing::SelectionSource::ManualSelection
    );
    assert_eq!(
        record.manual_selection.as_ref().expect("echo").model,
        "model-a"
    );
}

#[test]
fn ranking_module_contains_no_provider_network_clock_or_database_symbol() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sources = [
        "crates/impkeeper-core/src/adaptive_routing.rs",
        "crates/impkeeper-providers/src/adaptive_router.rs",
        "crates/impkeeper-providers/src/adaptive_escalation.rs",
        "crates/impkeeper-providers/src/adaptive_recommendation.rs",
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
