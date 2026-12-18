use std::path::Path;

use serde_json::Value;
use synapbench_core::clock::FixedClock;
use synapbench_core::event::EventType;
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::quota::{
    MAX_TELEMETRY_COST_MICROS, MAX_TELEMETRY_RATE_MICROS, TelemetryLabel, TelemetryPricingRates,
    TelemetryTokens,
};
use synapbench_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use synapbench_orchestrator::{Orchestrator, OrchestratorError};
use synapbench_storage::{CostEvidenceDraft, PricingSnapshotDraft, ReplayOutcome, StorageError};

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-cost-evidence-canary-wp06";

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    Orchestrator::open(path, clock, &mut DeterministicRandom::new(7)).expect("open orchestrator")
}

fn create_task(orch: &mut Orchestrator, project: &str, task: &str, clock: &FixedClock) {
    orch.database_mut()
        .create_task(project, task, clock, &Redactor::empty())
        .expect("create task");
}

fn error_label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(error) => error.label(),
    }
}

fn storage_label<T>(result: Result<T, StorageError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected storage refusal"),
        Err(StorageError::Quota(reason)) => reason,
        Err(StorageError::TaskNotFound { .. }) => "task_not_found",
        Err(StorageError::ProjectMismatch { .. }) => "project_mismatch",
        Err(_) => "other",
    }
}

fn canary_absent_from_db(db_path: &Path, canary: &str) -> bool {
    for path in [
        db_path.to_path_buf(),
        std::path::PathBuf::from(format!("{}-wal", db_path.display())),
    ] {
        if let Ok(bytes) = std::fs::read(&path)
            && bytes
                .windows(canary.len())
                .any(|window| window == canary.as_bytes())
        {
            return false;
        }
    }
    true
}

fn evidence_events(orch: &Orchestrator, project: &str, task: &str) -> Vec<(i64, Value)> {
    let outcome = orch
        .database()
        .replay(project, task, None)
        .expect("replay events");
    let ReplayOutcome::Events(page) = outcome else {
        panic!("unexpected resync");
    };
    page.events
        .into_iter()
        .filter(|event| event.event_type == EventType::CostEvidenceRecorded)
        .map(|event| (event.seq, event.payload))
        .collect()
}

struct FailingRedactor;

impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

fn eur_pricing<'a>() -> PricingSnapshotDraft<'a> {
    PricingSnapshotDraft {
        version: "pricing-2026-12",
        currency: "EUR",
        rates: TelemetryPricingRates {
            input_micros_per_million: 2_000_000,
            output_micros_per_million: 8_000_000,
            cache_read_micros_per_million: 500_000,
            cache_write_micros_per_million: 1_000_000,
        },
    }
}

fn base_tokens() -> TelemetryTokens {
    TelemetryTokens {
        input_tokens: Some(1_000_000),
        output_tokens: Some(50_000),
        reasoning_tokens: Some(20_000),
        cache_read_tokens: Some(200_000),
        cache_write_tokens: Some(100_000),
        uncached_tokens: None,
    }
}

#[test]
fn labels_cost_math_record_and_replay_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("evidence.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, "cost-task", &clock);
    let before = orch
        .database()
        .get_task(PROJECT, "cost-task")
        .expect("task before");

    let redactor = Redactor::empty();
    let reported = orch
        .record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "cost-task",
                token_label: TelemetryLabel::ProviderReported,
                tokens: base_tokens(),
                cost_label: TelemetryLabel::ProviderReported,
                cost_micros: Some(7_500_000),
                pricing: Some(eur_pricing()),
                note: Some("fixture provider report"),
            },
            &clock,
            &redactor,
        )
        .expect("reported evidence");
    assert!(reported.seq > 0);
    assert_eq!(reported.state_version, before.version);
    assert_eq!(reported.recorded_at, NOW);
    assert_eq!(reported.uncached_tokens, Some(800_000));
    assert_eq!(reported.cost_micros, Some(7_500_000));
    assert_eq!(
        reported.pricing_snapshot_version.as_deref(),
        Some("pricing-2026-12")
    );
    assert_eq!(reported.pricing_currency.as_deref(), Some("EUR"));
    assert_eq!(reported.note.as_deref(), Some("fixture provider report"));

    let measured = orch
        .record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "cost-task",
                token_label: TelemetryLabel::Measured,
                tokens: TelemetryTokens {
                    input_tokens: Some(100),
                    output_tokens: Some(20),
                    cache_read_tokens: Some(10),
                    cache_write_tokens: Some(0),
                    ..Default::default()
                },
                cost_label: TelemetryLabel::Measured,
                cost_micros: Some(5),
                pricing: Some(PricingSnapshotDraft {
                    version: "pricing-usd",
                    currency: "USD",
                    rates: TelemetryPricingRates {
                        input_micros_per_million: 1,
                        output_micros_per_million: 1,
                        cache_read_micros_per_million: 1,
                        cache_write_micros_per_million: 1,
                    },
                }),
                note: None,
            },
            &clock,
            &redactor,
        )
        .expect("measured evidence");
    assert_eq!(measured.uncached_tokens, Some(90));

    let calculated_inputs = TelemetryTokens {
        input_tokens: Some(1_000_000),
        output_tokens: Some(1_000_000),
        reasoning_tokens: Some(500_000),
        cache_read_tokens: Some(0),
        cache_write_tokens: Some(0),
        uncached_tokens: None,
    };
    let calculated = orch
        .record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "cost-task",
                token_label: TelemetryLabel::ProviderReported,
                tokens: calculated_inputs,
                cost_label: TelemetryLabel::Calculated,
                cost_micros: None,
                pricing: Some(eur_pricing()),
                note: None,
            },
            &clock,
            &redactor,
        )
        .expect("calculated evidence");
    assert_eq!(calculated.cost_micros, Some(10_000_000));
    let mut more_reasoning = calculated_inputs;
    more_reasoning.reasoning_tokens = Some(1_000_000);
    let calculated_again = orch
        .record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "cost-task",
                token_label: TelemetryLabel::ProviderReported,
                tokens: more_reasoning,
                cost_label: TelemetryLabel::Calculated,
                cost_micros: Some(10_000_000),
                pricing: Some(eur_pricing()),
                note: None,
            },
            &clock,
            &redactor,
        )
        .expect("calculated evidence with reasoning");
    assert_eq!(calculated_again.cost_micros, Some(10_000_000));

    let estimated = orch
        .record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "cost-task",
                token_label: TelemetryLabel::Estimated,
                tokens: TelemetryTokens {
                    input_tokens: Some(10),
                    output_tokens: Some(5),
                    cache_read_tokens: Some(0),
                    cache_write_tokens: Some(0),
                    ..Default::default()
                },
                cost_label: TelemetryLabel::Estimated,
                cost_micros: Some(42),
                pricing: Some(eur_pricing()),
                note: None,
            },
            &clock,
            &redactor,
        )
        .expect("estimated evidence");
    assert_eq!(estimated.cost_label, TelemetryLabel::Estimated);
    assert_eq!(estimated.cost_micros, Some(42));

    let unknown = orch
        .record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "cost-task",
                token_label: TelemetryLabel::Unknown,
                tokens: TelemetryTokens::default(),
                cost_label: TelemetryLabel::Unknown,
                cost_micros: None,
                pricing: None,
                note: None,
            },
            &clock,
            &redactor,
        )
        .expect("unknown evidence");
    assert!(unknown.input_tokens.is_none());
    assert!(unknown.uncached_tokens.is_none());
    assert!(unknown.cost_micros.is_none());
    assert!(unknown.pricing_currency.is_none());

    let after = orch
        .database()
        .get_task(PROJECT, "cost-task")
        .expect("task after");
    assert_eq!(before, after, "evidence must not mutate the task");

    let events = evidence_events(&orch, PROJECT, "cost-task");
    assert_eq!(events.len(), 6);
    assert_eq!(events[0].1["token_label"], "provider_reported");
    assert_eq!(events[0].1["cost_label"], "provider_reported");
    assert_eq!(events[0].1["uncached_tokens"], 800_000);
    assert_eq!(events[0].1["cost_micros"], 7_500_000);
    assert_eq!(events[0].1["pricing_currency"], "EUR");
    let keys: Vec<&str> = events[0]
        .1
        .as_object()
        .expect("payload object")
        .keys()
        .map(String::as_str)
        .collect();
    for forbidden in [
        "prompt",
        "raw_output",
        "response_body",
        "request_body",
        "reasoning_content",
    ] {
        assert!(!keys.contains(&forbidden));
    }
    assert_eq!(
        "cost_evidence_recorded"
            .parse::<EventType>()
            .expect("parse event type"),
        EventType::CostEvidenceRecorded
    );
    assert_eq!(
        EventType::CostEvidenceRecorded.as_str(),
        "cost_evidence_recorded"
    );
}

#[test]
fn redaction_fails_closed_and_never_leaks_canaries() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("redaction.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, "redact-task", &clock);
    let redactor = Redactor::new([CANARY]).expect("redactor");

    let canary_identity = error_label(orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: CANARY,
            task_id: "redact-task",
            token_label: TelemetryLabel::Unknown,
            tokens: TelemetryTokens::default(),
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        &clock,
        &redactor,
    ));
    assert_eq!(canary_identity, "telemetry_redaction");

    let canary_note = error_label(orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "redact-task",
            token_label: TelemetryLabel::ProviderReported,
            tokens: base_tokens(),
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(1),
            pricing: Some(eur_pricing()),
            note: Some(CANARY),
        },
        &clock,
        &redactor,
    ));
    assert_eq!(canary_note, "telemetry_redaction");

    let canary_pricing = error_label(orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "redact-task",
            token_label: TelemetryLabel::ProviderReported,
            tokens: base_tokens(),
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(1),
            pricing: Some(PricingSnapshotDraft {
                version: CANARY,
                currency: "EUR",
                rates: TelemetryPricingRates {
                    input_micros_per_million: 1,
                    output_micros_per_million: 1,
                    cache_read_micros_per_million: 1,
                    cache_write_micros_per_million: 1,
                },
            }),
            note: None,
        },
        &clock,
        &redactor,
    ));
    assert_eq!(canary_pricing, "telemetry_redaction");

    let failing = error_label(orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "redact-task",
            token_label: TelemetryLabel::Unknown,
            tokens: TelemetryTokens::default(),
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        &clock,
        &FailingRedactor,
    ));
    assert_eq!(failing, "telemetry_redaction");
    assert!(evidence_events(&orch, PROJECT, "redact-task").is_empty());
    assert!(
        canary_absent_from_db(&db_path, CANARY),
        "canary leaked after refused writes"
    );

    let overlong_note = "x".repeat(257);
    let note_refusals = [
        Some(""),
        Some("with\ncontrol"),
        Some(overlong_note.as_str()),
    ];
    for note in note_refusals {
        let label = error_label(orch.record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "redact-task",
                token_label: TelemetryLabel::Unknown,
                tokens: TelemetryTokens::default(),
                cost_label: TelemetryLabel::Unknown,
                cost_micros: None,
                pricing: None,
                note,
            },
            &clock,
            &redactor,
        ));
        assert_eq!(label, "telemetry_note");
    }

    let long_note = "n".repeat(256);
    orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "redact-task",
            token_label: TelemetryLabel::Unknown,
            tokens: TelemetryTokens::default(),
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: Some(&long_note),
        },
        &clock,
        &redactor,
    )
    .expect("bounded note accepted");
    assert_eq!(evidence_events(&orch, PROJECT, "redact-task").len(), 1);

    assert!(
        canary_absent_from_db(&db_path, CANARY),
        "canary leaked after accepted write"
    );
}

#[test]
fn validation_order_and_fixed_labels_fail_closed_without_writes() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("validation.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, "validation-task", &clock);
    create_task(&mut orch, OTHER, "foreign-task", &clock);
    let redactor = Redactor::empty();
    let before = orch
        .database()
        .get_task(PROJECT, "validation-task")
        .expect("task");

    // Missing task and foreign-project task fail before any event.
    assert_eq!(
        error_label(orch.record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "missing-task",
                token_label: TelemetryLabel::Unknown,
                tokens: TelemetryTokens::default(),
                cost_label: TelemetryLabel::Unknown,
                cost_micros: None,
                pricing: None,
                note: None,
            },
            &clock,
            &redactor,
        )),
        "task_not_found"
    );
    assert_eq!(
        error_label(orch.record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "foreign-task",
                token_label: TelemetryLabel::Unknown,
                tokens: TelemetryTokens::default(),
                cost_label: TelemetryLabel::Unknown,
                cost_micros: None,
                pricing: None,
                note: None,
            },
            &clock,
            &redactor,
        )),
        "project_mismatch"
    );
    assert_eq!(
        error_label(orch.record_cost_evidence(
            CostEvidenceDraft {
                project_id: "",
                task_id: "validation-task",
                token_label: TelemetryLabel::Unknown,
                tokens: TelemetryTokens::default(),
                cost_label: TelemetryLabel::Unknown,
                cost_micros: None,
                pricing: None,
                note: None,
            },
            &clock,
            &redactor,
        )),
        "telemetry_identity"
    );

    let mut refused = |draft: CostEvidenceDraft<'_>| {
        error_label(orch.record_cost_evidence(draft, &clock, &redactor))
    };
    let blank = |token_label, tokens, cost_label, cost_micros, pricing, note| CostEvidenceDraft {
        project_id: PROJECT,
        task_id: "validation-task",
        token_label,
        tokens,
        cost_label,
        cost_micros,
        pricing,
        note,
    };

    assert_eq!(
        refused(blank(
            TelemetryLabel::Calculated,
            base_tokens(),
            TelemetryLabel::Unknown,
            None,
            None,
            None
        )),
        "telemetry_label"
    );
    assert_eq!(
        refused(blank(
            TelemetryLabel::Unknown,
            base_tokens(),
            TelemetryLabel::Unknown,
            None,
            None,
            None
        )),
        "telemetry_tokens"
    );
    assert_eq!(
        refused(blank(
            TelemetryLabel::ProviderReported,
            TelemetryTokens::default(),
            TelemetryLabel::Unknown,
            None,
            None,
            None
        )),
        "telemetry_tokens"
    );
    let bad_cache = TelemetryTokens {
        input_tokens: Some(5),
        cache_read_tokens: Some(6),
        ..Default::default()
    };
    assert_eq!(
        refused(blank(
            TelemetryLabel::ProviderReported,
            bad_cache,
            TelemetryLabel::Unknown,
            None,
            None,
            None
        )),
        "telemetry_tokens"
    );
    let bad_uncached = TelemetryTokens {
        input_tokens: Some(10),
        cache_read_tokens: Some(3),
        uncached_tokens: Some(3),
        ..Default::default()
    };
    assert_eq!(
        refused(blank(
            TelemetryLabel::ProviderReported,
            bad_uncached,
            TelemetryLabel::Unknown,
            None,
            None,
            None
        )),
        "telemetry_tokens"
    );
    let bad_reasoning = TelemetryTokens {
        output_tokens: Some(3),
        reasoning_tokens: Some(4),
        ..Default::default()
    };
    assert_eq!(
        refused(blank(
            TelemetryLabel::ProviderReported,
            bad_reasoning,
            TelemetryLabel::Unknown,
            None,
            None,
            None
        )),
        "telemetry_tokens"
    );

    // Pricing validation order.
    let bad_currency = PricingSnapshotDraft {
        version: "pricing-1",
        currency: "eur",
        rates: TelemetryPricingRates {
            input_micros_per_million: 1,
            output_micros_per_million: 1,
            cache_read_micros_per_million: 1,
            cache_write_micros_per_million: 1,
        },
    };
    assert_eq!(
        refused(blank(
            TelemetryLabel::Unknown,
            TelemetryTokens::default(),
            TelemetryLabel::ProviderReported,
            Some(1),
            Some(bad_currency),
            None
        )),
        "telemetry_pricing"
    );
    let bad_rate = PricingSnapshotDraft {
        version: "pricing-1",
        currency: "EUR",
        rates: TelemetryPricingRates {
            input_micros_per_million: MAX_TELEMETRY_RATE_MICROS + 1,
            output_micros_per_million: 1,
            cache_read_micros_per_million: 1,
            cache_write_micros_per_million: 1,
        },
    };
    assert_eq!(
        refused(blank(
            TelemetryLabel::Unknown,
            TelemetryTokens::default(),
            TelemetryLabel::ProviderReported,
            Some(1),
            Some(bad_rate),
            None
        )),
        "telemetry_pricing"
    );

    // Cost validation order and labels.
    assert_eq!(
        refused(blank(
            TelemetryLabel::Unknown,
            TelemetryTokens::default(),
            TelemetryLabel::Unknown,
            Some(1),
            None,
            None
        )),
        "telemetry_cost"
    );
    assert_eq!(
        refused(blank(
            TelemetryLabel::ProviderReported,
            base_tokens(),
            TelemetryLabel::ProviderReported,
            Some(1),
            None,
            None
        )),
        "telemetry_cost"
    );
    assert_eq!(
        refused(blank(
            TelemetryLabel::ProviderReported,
            base_tokens(),
            TelemetryLabel::ProviderReported,
            Some(MAX_TELEMETRY_COST_MICROS + 1),
            Some(eur_pricing()),
            None
        )),
        "telemetry_cost"
    );
    assert_eq!(
        refused(blank(
            TelemetryLabel::ProviderReported,
            base_tokens(),
            TelemetryLabel::Calculated,
            None,
            None,
            None
        )),
        "telemetry_cost"
    );
    assert_eq!(
        refused(blank(
            TelemetryLabel::ProviderReported,
            base_tokens(),
            TelemetryLabel::Calculated,
            Some(1),
            Some(eur_pricing()),
            None
        )),
        "telemetry_cost"
    );
    // Missing billing category cannot be treated as zero for calculated cost.
    let missing_category = TelemetryTokens {
        input_tokens: Some(10),
        output_tokens: Some(10),
        cache_read_tokens: Some(0),
        ..Default::default()
    };
    assert_eq!(
        refused(blank(
            TelemetryLabel::ProviderReported,
            missing_category,
            TelemetryLabel::Calculated,
            None,
            Some(eur_pricing()),
            None
        )),
        "telemetry_tokens"
    );

    let after = orch
        .database()
        .get_task(PROJECT, "validation-task")
        .expect("task");
    assert_eq!(before, after);
    assert!(evidence_events(&orch, PROJECT, "validation-task").is_empty());
    assert!(evidence_events(&orch, OTHER, "foreign-task").is_empty());
}

#[test]
fn listing_pages_beyond_cap_and_stays_project_scoped() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("listing.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, "page-task", &clock);
    create_task(&mut orch, OTHER, "other-task", &clock);
    let redactor = Redactor::empty();
    let mut seqs = Vec::new();
    for index in 0..300u64 {
        let record = orch
            .record_cost_evidence(
                CostEvidenceDraft {
                    project_id: PROJECT,
                    task_id: "page-task",
                    token_label: TelemetryLabel::ProviderReported,
                    tokens: TelemetryTokens {
                        input_tokens: Some(index + 1),
                        output_tokens: Some(1),
                        cache_read_tokens: Some(0),
                        cache_write_tokens: Some(0),
                        ..Default::default()
                    },
                    cost_label: TelemetryLabel::ProviderReported,
                    cost_micros: Some(1),
                    pricing: Some(eur_pricing()),
                    note: None,
                },
                &clock,
                &redactor,
            )
            .expect("record evidence");
        seqs.push(record.seq);
    }
    orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: OTHER,
            task_id: "other-task",
            token_label: TelemetryLabel::Unknown,
            tokens: TelemetryTokens::default(),
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        &clock,
        &redactor,
    )
    .expect("other project evidence");

    let first = orch
        .list_cost_evidence(PROJECT, 0, 256)
        .expect("first page");
    assert_eq!(first.len(), 256);
    assert_eq!(first[0].seq, seqs[0]);
    assert_eq!(first[255].seq, seqs[255]);
    let second = orch
        .list_cost_evidence(PROJECT, first.last().unwrap().seq, 256)
        .expect("second page");
    assert_eq!(second.len(), 44);
    assert_eq!(second[0].seq, seqs[256]);
    assert_eq!(second.last().unwrap().seq, seqs[299]);
    assert!(
        first
            .iter()
            .chain(second.iter())
            .all(|record| record.project_id == PROJECT && record.task_id == "page-task")
    );
    let other = orch
        .list_cost_evidence(OTHER, 0, 256)
        .expect("other listing");
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].project_id, OTHER);

    let summary = orch
        .cost_evidence_summary(PROJECT)
        .expect("summary unaffected by cap");
    assert_eq!(summary.records, 300);
    assert_eq!(
        orch.list_cost_evidence(PROJECT, 0, 0)
            .err()
            .map(|error| error.label()),
        Some("telemetry_limit")
    );
    assert_eq!(
        orch.list_cost_evidence(PROJECT, 0, 257)
            .err()
            .map(|error| error.label()),
        Some("telemetry_limit")
    );
    assert_eq!(
        orch.list_cost_evidence(PROJECT, -1, 10)
            .err()
            .map(|error| error.label()),
        Some("telemetry_limit")
    );
    let storage_list_label =
        storage_label(orch.database().list_cost_evidence("bad project!", 0, 10));
    assert_eq!(storage_list_label, "telemetry_identity");
}

#[test]
fn summary_separates_labels_and_currencies_without_inventing_unknowns() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("summary.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, "summary-task", &clock);
    let redactor = Redactor::empty();
    let usd_pricing = PricingSnapshotDraft {
        version: "pricing-usd",
        currency: "USD",
        rates: TelemetryPricingRates {
            input_micros_per_million: 1,
            output_micros_per_million: 1,
            cache_read_micros_per_million: 1,
            cache_write_micros_per_million: 1,
        },
    };
    let usd_measured = CostEvidenceDraft {
        project_id: PROJECT,
        task_id: "summary-task",
        token_label: TelemetryLabel::Measured,
        tokens: TelemetryTokens {
            input_tokens: Some(10),
            output_tokens: Some(2),
            cache_read_tokens: Some(4),
            cache_write_tokens: Some(1),
            ..Default::default()
        },
        cost_label: TelemetryLabel::Measured,
        cost_micros: Some(7),
        pricing: Some(usd_pricing),
        note: None,
    };
    let mut second_usd = usd_measured.clone();
    orch.record_cost_evidence(usd_measured, &clock, &redactor)
        .expect("measured");
    second_usd.cost_micros = Some(3);
    orch.record_cost_evidence(second_usd, &clock, &redactor)
        .expect("measured second");
    orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "summary-task",
            token_label: TelemetryLabel::ProviderReported,
            tokens: base_tokens(),
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(100),
            pricing: Some(eur_pricing()),
            note: None,
        },
        &clock,
        &redactor,
    )
    .expect("provider reported");
    orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "summary-task",
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(1_000_000),
                output_tokens: Some(1_000_000),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                ..Default::default()
            },
            cost_label: TelemetryLabel::Calculated,
            cost_micros: None,
            pricing: Some(eur_pricing()),
            note: None,
        },
        &clock,
        &redactor,
    )
    .expect("calculated");
    orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "summary-task",
            token_label: TelemetryLabel::Estimated,
            tokens: TelemetryTokens {
                input_tokens: Some(5),
                output_tokens: Some(1),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                ..Default::default()
            },
            cost_label: TelemetryLabel::Estimated,
            cost_micros: Some(50),
            pricing: Some(eur_pricing()),
            note: None,
        },
        &clock,
        &redactor,
    )
    .expect("estimated");
    orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "summary-task",
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                output_tokens: Some(9),
                ..Default::default()
            },
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        &clock,
        &redactor,
    )
    .expect("unknown cost");
    orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "summary-task",
            token_label: TelemetryLabel::Unknown,
            tokens: TelemetryTokens::default(),
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        &clock,
        &redactor,
    )
    .expect("fully unknown");

    let summary = orch.cost_evidence_summary(PROJECT).expect("summary");
    assert_eq!(summary.records, 7);
    assert_eq!(summary.unknown_cost_records, 2);
    let cost_counts: Vec<(TelemetryLabel, u64)> = summary
        .cost_label_records
        .iter()
        .map(|row| (row.label, row.records))
        .collect();
    assert_eq!(
        cost_counts,
        vec![
            (TelemetryLabel::Measured, 2),
            (TelemetryLabel::ProviderReported, 1),
            (TelemetryLabel::Calculated, 1),
            (TelemetryLabel::Estimated, 1),
            (TelemetryLabel::Unknown, 2),
        ]
    );
    let token_counts: Vec<(TelemetryLabel, u64)> = summary
        .token_label_records
        .iter()
        .map(|row| (row.label, row.records))
        .collect();
    assert_eq!(
        token_counts,
        vec![
            (TelemetryLabel::Measured, 2),
            (TelemetryLabel::ProviderReported, 3),
            (TelemetryLabel::Calculated, 0),
            (TelemetryLabel::Estimated, 1),
            (TelemetryLabel::Unknown, 1),
        ]
    );
    assert_eq!(summary.currency_totals.len(), 2);
    let eur = &summary.currency_totals[0];
    assert_eq!(eur.currency, "EUR");
    assert_eq!(eur.provider_reported_micros, 100);
    assert_eq!(eur.calculated_micros, 10_000_000);
    assert_eq!(eur.estimated_micros, 50);
    assert_eq!(eur.measured_micros, 0);
    let usd = &summary.currency_totals[1];
    assert_eq!(usd.currency, "USD");
    assert_eq!(usd.measured_micros, 10);
    assert_eq!(usd.provider_reported_micros, 0);
    // Unknown rows contribute no token totals and are never rendered as zero.
    let unknown_totals = summary
        .token_totals
        .iter()
        .find(|row| row.label == TelemetryLabel::Unknown)
        .expect("unknown row");
    assert_eq!(unknown_totals.records, 1);
    assert_eq!(unknown_totals.input_tokens, None);
    assert_eq!(unknown_totals.output_tokens, None);
    assert_eq!(unknown_totals.reasoning_tokens, None);
    assert_eq!(unknown_totals.cache_read_tokens, None);
    assert_eq!(unknown_totals.cache_write_tokens, None);
    assert_eq!(unknown_totals.uncached_tokens, None);
    let reported_totals = summary
        .token_totals
        .iter()
        .find(|row| row.label == TelemetryLabel::ProviderReported)
        .expect("reported row");
    assert_eq!(reported_totals.input_tokens, Some(1_000_000 + 1_000_000));
    assert_eq!(reported_totals.uncached_tokens, Some(800_000 + 1_000_000));
    assert_eq!(reported_totals.output_tokens, Some(50_000 + 1_000_000 + 9));
    assert_eq!(reported_totals.reasoning_tokens, Some(20_000));
    let measured_totals = summary
        .token_totals
        .iter()
        .find(|row| row.label == TelemetryLabel::Measured)
        .expect("measured row");
    assert_eq!(measured_totals.input_tokens, Some(20));
    assert_eq!(measured_totals.uncached_tokens, Some(12));
}

#[test]
fn malformed_stored_payload_fails_listing_and_summary_closed() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("tamper.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, "tamper-task", &clock);
    let redactor = Redactor::empty();
    let record = orch
        .record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "tamper-task",
                token_label: TelemetryLabel::ProviderReported,
                tokens: base_tokens(),
                cost_label: TelemetryLabel::ProviderReported,
                cost_micros: Some(7_500_000),
                pricing: Some(eur_pricing()),
                note: None,
            },
            &clock,
            &redactor,
        )
        .expect("record evidence");
    let connection = rusqlite::Connection::open(&db_path).expect("second connection");
    let payload_json: String = connection
        .query_row(
            "SELECT payload_json FROM events WHERE seq = ?1",
            [record.seq],
            |row| row.get(0),
        )
        .expect("payload");
    let tampered = payload_json.replace(
        "\"cost_micros\":7500000",
        "\"cost_micros\":99999999999999999",
    );
    assert_ne!(tampered, payload_json);
    connection
        .execute(
            "UPDATE events SET payload_json = ?1 WHERE seq = ?2",
            rusqlite::params![tampered, record.seq],
        )
        .expect("tamper");
    assert_eq!(
        orch.list_cost_evidence(PROJECT, 0, 256)
            .err()
            .map(|error| error.label()),
        Some("telemetry_payload")
    );
    assert_eq!(
        orch.cost_evidence_summary(PROJECT)
            .err()
            .map(|error| error.label()),
        Some("telemetry_payload")
    );
}

#[test]
fn retention_pruning_removes_evidence_and_requires_resync() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("retention.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, PROJECT, "retain-task", &clock);
    let redactor = Redactor::empty();
    let record = |orch: &mut Orchestrator, cost: u64| {
        orch.record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: "retain-task",
                token_label: TelemetryLabel::Unknown,
                tokens: TelemetryTokens::default(),
                cost_label: TelemetryLabel::ProviderReported,
                cost_micros: Some(cost),
                pricing: Some(eur_pricing()),
                note: None,
            },
            &clock,
            &redactor,
        )
        .expect("record evidence")
    };
    let first = record(&mut orch, 11);
    let ReplayOutcome::Events(page) = orch
        .database()
        .replay(PROJECT, "retain-task", None)
        .expect("replay")
    else {
        panic!("unexpected resync");
    };
    let cursor_after_first = page.next_cursor.expect("cursor");
    let second = record(&mut orch, 22);
    let third = record(&mut orch, 33);

    let pruned = orch
        .database_mut()
        .prune_events_before(PROJECT, "retain-task", third.seq)
        .expect("prune");
    assert!(pruned > 0);
    let listed = orch.list_cost_evidence(PROJECT, 0, 256).expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].seq, third.seq);
    assert!(listed[0].seq > second.seq);
    assert!(listed[0].seq > first.seq);
    let summary = orch.cost_evidence_summary(PROJECT).expect("summary");
    assert_eq!(summary.records, 1);
    assert_eq!(summary.currency_totals[0].provider_reported_micros, 33);

    match orch
        .database()
        .replay(PROJECT, "retain-task", Some(&cursor_after_first))
        .expect("replay with old cursor")
    {
        ReplayOutcome::ResyncRequired {
            cursor_seq,
            min_seq,
        } => {
            assert_eq!(cursor_seq, first.seq);
            assert_eq!(min_seq, third.seq);
        }
        ReplayOutcome::Events(_) => panic!("expected resync after pruning"),
    }
}
