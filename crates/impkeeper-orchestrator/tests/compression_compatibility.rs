//! Round 26 Q312/Q313: typed compression-compatibility signals suppress
//! compression per project, model and action until the owner clears them.

use impkeeper_context::{FilterCategory, RotationResource};
use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_orchestrator::{
    ActionOutput, ActionOutputDraft, CompressionRequestDraft, CompressionResult,
    CompressionSignalDraft, ContextInspectorDraft, MAX_ACTIVE_COMPRESSION_SIGNALS,
    MAX_COMPRESSION_SIGNALS_PER_TASK, Orchestrator, OrchestratorError, SaturationScope,
};
use impkeeper_storage::{Database, MIGRATIONS, ReplayOutcome, StorageError};
use rusqlite::Connection;
use serde_json::Value;

const NOW: i64 = 1_767_225_600;
const LOG: &str = "same line\nsame line\nsame line\nerror: boom\n";

struct ChangingRedactor;

impl PayloadRedactor for ChangingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Ok(Value::Null)
    }
}

fn open(path: &std::path::Path) -> Orchestrator {
    Orchestrator::open(
        path,
        &FixedClock::new(NOW),
        &mut DeterministicRandom::new(7),
    )
    .expect("open orchestrator")
}

fn create_task(orch: &mut Orchestrator, project: &str, task: &str) {
    orch.database_mut()
        .create_task(project, task, &FixedClock::new(NOW), &Redactor::empty())
        .expect("create task");
}

fn label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(error) => error.label(),
    }
}

fn signal<'a>(model: &'a str, action: &'a str) -> CompressionSignalDraft<'a> {
    CompressionSignalDraft {
        project_id: "project",
        task_id: "task-1",
        model,
        action,
        actor: "host",
    }
}

fn report(orch: &mut Orchestrator, model: &str, action: &str) -> u32 {
    orch.report_compression_incompatibility(
        signal(model, action),
        &FixedClock::new(NOW),
        &Redactor::empty(),
    )
    .expect("report")
    .signal_seq
}

fn output(
    orch: &Orchestrator,
    project: &str,
    model: &str,
    action: &str,
    content: &str,
    max_bytes: usize,
) -> ActionOutput {
    let task_id = if project == "other" {
        "task-2"
    } else {
        "task-1"
    };
    orch.compress_action_output(ActionOutputDraft {
        project_id: project,
        task_id,
        model,
        action,
        category: FilterCategory::Logs,
        content,
        max_bytes,
    })
    .expect("action output")
}

fn semantic(orch: &mut Orchestrator, model: &str, action: &str) -> CompressionResult {
    orch.request_semantic_compression(
        CompressionRequestDraft {
            project_id: "project",
            task_id: "task-1",
            model,
            action,
            resource: RotationResource {
                tokens_before: 900,
                tokens_after: 300,
            },
        },
        &FixedClock::new(NOW),
        &Redactor::empty(),
    )
    .expect("semantic request")
}

fn inspector_signals(orch: &Orchestrator) -> Vec<(String, String)> {
    orch.context_inspector(
        ContextInspectorDraft {
            project_id: "project",
            task_id: "task-1",
            sections: &[],
        },
        &Redactor::empty(),
    )
    .expect("inspector")
    .compression_signals
    .into_iter()
    .map(|signal| (signal.model, signal.action))
    .collect()
}

fn events(orch: &Orchestrator) -> usize {
    match orch
        .database()
        .replay("project", "task-1", None)
        .expect("replay")
    {
        ReplayOutcome::Events(page) => page.events.len(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

#[test]
fn signal_suppresses_compression_only_for_its_model_and_action() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let mut orch = open(&path);
    create_task(&mut orch, "project", "task-1");
    create_task(&mut orch, "other", "task-2");
    assert!(matches!(
        output(&orch, "project", "model-a", "run_tests", LOG, 4096),
        ActionOutput::Compressed { .. }
    ));
    let task = orch.database().get_task("project", "task-1").unwrap();
    let before = events(&orch);

    report(&mut orch, "model-a", "run_tests");
    drop(orch);
    let mut orch = open(&path);

    // Distinct from task failure: no task or event change.
    assert_eq!(orch.database().get_task("project", "task-1").unwrap(), task);
    assert_eq!(events(&orch), before);
    assert_eq!(
        output(&orch, "project", "model-a", "run_tests", LOG, 4096),
        ActionOutput::Uncompressed {
            content: LOG.to_string()
        }
    );
    assert_eq!(
        semantic(&mut orch, "model-a", "run_tests"),
        CompressionResult::Suppressed
    );
    assert_eq!(
        orch.compression_request_state("project", "task-1").unwrap(),
        0
    );
    for (project, model, action) in [
        ("project", "model-b", "run_tests"),
        ("project", "model-a", "read_file"),
        ("other", "model-a", "run_tests"),
    ] {
        assert!(matches!(
            output(&orch, project, model, action, LOG, 4096),
            ActionOutput::Compressed { .. }
        ));
    }
    assert!(matches!(
        semantic(&mut orch, "model-b", "run_tests"),
        CompressionResult::Allowed { .. }
    ));
    assert_eq!(
        inspector_signals(&orch),
        [("model-a".to_string(), "run_tests".to_string())]
    );

    // Too large uncompressed: reported for the Q76 path, never filtered.
    let large = "same line\n".repeat(100);
    assert_eq!(
        output(&orch, "project", "model-a", "run_tests", &large, 256),
        ActionOutput::DoesNotFit {
            byte_len: large.len(),
            max_bytes: 256
        }
    );
}

fn report_as(
    orch: &mut Orchestrator,
    task_id: &str,
    model: &str,
    action: &str,
) -> Result<u32, OrchestratorError> {
    orch.report_compression_incompatibility(
        CompressionSignalDraft {
            task_id,
            ..signal(model, action)
        },
        &FixedClock::new(NOW),
        &Redactor::empty(),
    )
    .map(|signal| signal.signal_seq)
}

fn compressed(orch: &Orchestrator, task_id: &str, model: &str, action: &str) -> bool {
    matches!(
        orch.compress_action_output(ActionOutputDraft {
            project_id: "project",
            task_id,
            model,
            action,
            category: FilterCategory::Logs,
            content: LOG,
            max_bytes: 4096,
        })
        .expect("action output"),
        ActionOutput::Compressed { .. }
    )
}

fn saturations(orch: &Orchestrator, task_id: &str) -> Vec<(SaturationScope, String)> {
    orch.context_inspector(
        ContextInspectorDraft {
            project_id: "project",
            task_id,
            sections: &[],
        },
        &Redactor::empty(),
    )
    .expect("inspector")
    .compression_saturations
    .into_iter()
    .map(|marker| (marker.scope, marker.action))
    .collect()
}

fn clear_signal(orch: &mut Orchestrator, project: &str, action: &str) -> &'static str {
    match orch.clear_compression_signal(
        project,
        "model-a",
        action,
        "owner",
        &FixedClock::new(NOW),
        &Redactor::empty(),
    ) {
        Ok(_) => "cleared",
        Err(error) => error.label(),
    }
}

fn clear_saturation(orch: &mut Orchestrator, task_id: Option<&str>) -> &'static str {
    match orch.clear_compression_saturation(
        "project",
        task_id,
        "owner",
        &FixedClock::new(NOW),
        &Redactor::empty(),
    ) {
        Ok(_) => "cleared",
        Err(error) => error.label(),
    }
}

#[test]
fn refused_task_report_suppresses_the_task_until_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let mut orch = open(&path);
    create_task(&mut orch, "project", "task-1");
    create_task(&mut orch, "project", "task-3");
    create_task(&mut orch, "other", "task-2");
    let first = report(&mut orch, "model-a", "action-0");
    assert_eq!(report(&mut orch, "model-a", "action-0"), first);
    for index in 1..MAX_COMPRESSION_SIGNALS_PER_TASK {
        report(&mut orch, "model-a", &format!("action-{index}"));
    }
    assert!(compressed(&orch, "task-1", "model-a", "one-more"));
    assert_eq!(
        label(report_as(&mut orch, "task-1", "model-a", "one-more")),
        "context_compression_signal_limit"
    );
    drop(orch);
    let mut orch = open(&path);

    // Every model and action of the task, on both paths; no other task.
    assert!(!compressed(&orch, "task-1", "model-a", "one-more"));
    assert!(!compressed(&orch, "task-1", "model-b", "read_file"));
    assert_eq!(
        semantic(&mut orch, "model-b", "read_file"),
        CompressionResult::Suppressed
    );
    assert!(compressed(&orch, "task-3", "model-a", "one-more"));
    assert_eq!(
        saturations(&orch, "task-1"),
        [(SaturationScope::Task, "one-more".to_string())]
    );
    assert!(saturations(&orch, "task-3").is_empty());

    // Another project neither lists nor clears these records.
    let other = orch
        .context_inspector(
            ContextInspectorDraft {
                project_id: "other",
                task_id: "task-2",
                sections: &[],
            },
            &Redactor::empty(),
        )
        .expect("other inspector");
    assert!(other.compression_signals.is_empty());
    assert!(other.compression_saturations.is_empty());
    assert_eq!(
        clear_signal(&mut orch, "other", "action-0"),
        "context_compression_signal_missing"
    );

    assert_eq!(clear_saturation(&mut orch, Some("task-1")), "cleared");
    assert_eq!(
        clear_saturation(&mut orch, Some("task-1")),
        "context_compression_signal_missing"
    );
    assert!(compressed(&orch, "task-1", "model-a", "one-more"));

    // A cleared pair compresses again and can be reported again.
    assert!(!compressed(&orch, "task-1", "model-a", "action-0"));
    assert_eq!(clear_signal(&mut orch, "project", "action-0"), "cleared");
    assert!(compressed(&orch, "task-1", "model-a", "action-0"));
    report(&mut orch, "model-a", "action-0");
    assert!(!compressed(&orch, "task-1", "model-a", "action-0"));
    assert!(saturations(&orch, "task-1").is_empty());
}

#[test]
fn refused_project_report_suppresses_the_project_until_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let mut orch = open(&path);
    create_task(&mut orch, "project", "task-1");
    create_task(&mut orch, "other", "task-2");
    for index in 0..MAX_ACTIVE_COMPRESSION_SIGNALS {
        let task = format!("fill-{}", index / MAX_COMPRESSION_SIGNALS_PER_TASK);
        if index % MAX_COMPRESSION_SIGNALS_PER_TASK == 0 {
            create_task(&mut orch, "project", &task);
        }
        report_as(&mut orch, &task, "model-a", &format!("action-{index}")).expect("report");
    }
    assert!(compressed(&orch, "task-1", "model-a", "one-more"));
    assert_eq!(
        label(report_as(&mut orch, "task-1", "model-a", "one-more")),
        "context_compression_signal_limit"
    );
    drop(orch);
    let mut orch = open(&path);

    assert!(!compressed(&orch, "task-1", "model-a", "one-more"));
    assert!(!compressed(&orch, "fill-0", "model-b", "read_file"));
    assert_eq!(
        semantic(&mut orch, "model-b", "read_file"),
        CompressionResult::Suppressed
    );
    assert!(matches!(
        output(&orch, "other", "model-a", "one-more", LOG, 4096),
        ActionOutput::Compressed { .. }
    ));
    assert_eq!(
        saturations(&orch, "task-1"),
        [(SaturationScope::Project, "one-more".to_string())]
    );
    assert_eq!(
        inspector_signals(&orch).len(),
        MAX_ACTIVE_COMPRESSION_SIGNALS as usize
    );
    assert_eq!(clear_saturation(&mut orch, None), "cleared");
    assert!(compressed(&orch, "task-1", "model-a", "one-more"));
}

#[test]
fn invalid_reports_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let mut orch = open(&dir.path().join("db.sqlite"));
    create_task(&mut orch, "project", "task-1");
    let clock = FixedClock::new(NOW);
    for (model, action) in [("", "run_tests"), ("model-a", "free text report")] {
        assert_eq!(
            label(orch.report_compression_incompatibility(
                signal(model, action),
                &clock,
                &Redactor::empty(),
            )),
            "context_identity"
        );
    }
    assert_eq!(
        label(orch.report_compression_incompatibility(
            signal("model-a", "run_tests"),
            &clock,
            &ChangingRedactor,
        )),
        "context_compression_signal_redaction"
    );
    assert!(inspector_signals(&orch).is_empty());
}

/// Every gated entry point refuses with the one schema label.
fn assert_schema_refused(path: &std::path::Path) {
    let mut db = Database::open(path).expect("open without migrating");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let expected = StorageError::Context("context_compression_signal_schema").to_string();
    let refusals = [
        db.compress_action_output(ActionOutputDraft {
            project_id: "project",
            task_id: "task-1",
            model: "model-a",
            action: "run_tests",
            category: FilterCategory::Logs,
            content: LOG,
            max_bytes: 4096,
        })
        .map(|_| ()),
        db.request_semantic_compression(
            CompressionRequestDraft {
                project_id: "project",
                task_id: "task-1",
                model: "model-a",
                action: "run_tests",
                resource: RotationResource {
                    tokens_before: 900,
                    tokens_after: 300,
                },
            },
            &clock,
            &redactor,
        )
        .map(|_| ()),
        db.report_compression_incompatibility(signal("model-a", "run_tests"), &clock, &redactor)
            .map(|_| ()),
        db.clear_compression_signal(
            "project",
            "model-a",
            "run_tests",
            "owner",
            &clock,
            &redactor,
        )
        .map(|_| ()),
        db.clear_compression_saturation("project", None, "owner", &clock, &redactor)
            .map(|_| ()),
        db.context_inspector(
            ContextInspectorDraft {
                project_id: "project",
                task_id: "task-1",
                sections: &[],
            },
            &redactor,
        )
        .map(|_| ()),
        db.active_compression_signals("project").map(|_| ()),
    ];
    for refusal in refusals {
        assert_eq!(refusal.unwrap_err().to_string(), expected);
    }
}

#[test]
fn prior_and_drifted_schemas_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&legacy).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 39) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    drop(raw);
    assert_schema_refused(&legacy);

    let drifted = dir.path().join("drifted.sqlite");
    drop(open(&drifted));
    Connection::open(&drifted)
        .unwrap()
        .execute_batch("ALTER TABLE context_compression_signals ADD COLUMN extra TEXT")
        .unwrap();
    assert_schema_refused(&drifted);
}
