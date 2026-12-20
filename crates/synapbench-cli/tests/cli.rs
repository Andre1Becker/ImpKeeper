use std::process::{Command, Output};

use serde_json::Value;
use synapbench_core::clock::FixedClock;
use synapbench_core::event::{EventType, NewEvent};
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::Redactor;
use synapbench_core::task::TaskStatus;
use synapbench_storage::{Database, ReplayOutcome, Transition};

const NOW: i64 = 1_767_225_600;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_synapbench"))
}

fn run(args: &[&str]) -> Output {
    cli().args(args).output().expect("run cli")
}

fn json_stdout(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "cli failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("json stdout")
}

#[test]
fn migrate_and_replay_round_trip_through_cli() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("cli.sqlite");
    let db_arg = db_path.to_str().expect("path");

    let out = run(&["migrate", "--db", db_arg]);
    let value = json_stdout(&out);
    assert_eq!(value["schema_version"], synapbench_core::DB_SCHEMA_VERSION);
    let applied = value["applied"].as_array().expect("applied");
    assert_eq!(applied.len(), synapbench_storage::MIGRATIONS.len());
    assert_eq!(
        applied.last().expect("latest migration")["name"],
        "0031_activity_achievements"
    );

    let out = run(&["migrate", "--db", db_arg]);
    let value = json_stdout(&out);
    assert_eq!(value["applied"].as_array().expect("applied").len(), 0);

    // Seed deterministic events through the library, then replay via CLI.
    let clock = FixedClock::new(NOW);
    let mut random = DeterministicRandom::new(21);
    let redactor = Redactor::empty();
    let mut db = Database::open_migrated(&db_path, &clock, &mut random).expect("open");
    let first = db
        .create_task("project-a", "task-1", &clock, &redactor)
        .expect("create");
    db.transition_task(
        &Transition {
            project_id: "project-a",
            task_id: "task-1",
            expected_version: 1,
            new_status: TaskStatus::Running,
            wait_reason: None,
            step: Some(1),
            events: vec![NewEvent::new(
                EventType::TaskStatusChanged,
                serde_json::json!({"note": "second"}),
            )],
        },
        &clock,
        &redactor,
    )
    .expect("transition");
    db.save_checkpoint(
        "project-a",
        "task-1",
        1,
        &serde_json::json!({"progress": 1}),
        &clock,
        &redactor,
    )
    .expect("checkpoint");
    let secret = db.cursor_secret().expect("secret");
    let cursor = synapbench_core::cursor::encode_cursor(&secret, "project-a", "task-1", first.seq)
        .expect("cursor");

    let out = run(&[
        "replay",
        "--db",
        db_arg,
        "--project",
        "project-a",
        "--task",
        "task-1",
        "--cursor",
        &cursor,
    ]);
    let value = json_stdout(&out);
    let events = value["events"].as_array().expect("events array");
    assert_eq!(events.len(), 2);
    let seqs: Vec<i64> = events
        .iter()
        .map(|event| event["seq"].as_i64().expect("seq"))
        .collect();
    assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(value["next_cursor"].is_string());

    // Replay from the returned cursor yields no duplicate display.
    let next_cursor = value["next_cursor"].as_str().expect("cursor string");
    let out = run(&[
        "replay",
        "--db",
        db_arg,
        "--project",
        "project-a",
        "--task",
        "task-1",
        "--cursor",
        next_cursor,
    ]);
    let value = json_stdout(&out);
    assert_eq!(value["events"].as_array().expect("events").len(), 0);

    // Full replay without a cursor and verify raw SQLite state matches replay.
    let out = run(&[
        "replay",
        "--db",
        db_arg,
        "--project",
        "project-a",
        "--task",
        "task-1",
    ]);
    let value = json_stdout(&out);
    let all_events = value["events"].as_array().expect("events");
    assert_eq!(all_events.len(), 3);
    let last_state_version = all_events
        .last()
        .expect("last")
        .get("state_version")
        .and_then(Value::as_u64)
        .expect("state_version");
    let task = match db.replay("project-a", "task-1", None).expect("replay") {
        ReplayOutcome::Events(page) => page,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert_eq!(task.events.len(), all_events.len());
    assert_eq!(
        db.get_task("project-a", "task-1").expect("task").version,
        last_state_version as u32
    );
}

#[test]
fn default_environment_rejects_live_provider_calls() {
    let routes = r#"[{"provider":"deepseek","account_id":"deepseek-api","mode":"api_key","total":{"amount":10,"currency":"USD"},"per_run":{"amount":2,"currency":"USD"}}]"#;
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env_remove("SYNAPBENCH_ALLOW_LIVE_CALLS")
        .env_remove("SYNAPBENCH_LIVE_ROUTES")
        .env_remove("SYNAPBENCH_COST_CEILING_EUR")
        .output()
        .expect("run guard");
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("live calls disabled"));

    // Explicitly enabling live calls without route rules still fails closed.
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env("SYNAPBENCH_ALLOW_LIVE_CALLS", "1")
        .env_remove("SYNAPBENCH_LIVE_ROUTES")
        .output()
        .expect("run guard");
    assert!(out.status.success(), "missing rules must stay denied");
    assert!(String::from_utf8_lossy(&out.stdout).contains("live_route_missing"));

    // The legacy EUR ceiling variable authorizes nothing (Q269).
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env("SYNAPBENCH_ALLOW_LIVE_CALLS", "1")
        .env("SYNAPBENCH_COST_CEILING_EUR", "5")
        .env_remove("SYNAPBENCH_LIVE_ROUTES")
        .output()
        .expect("run guard");
    assert!(
        out.status.success(),
        "legacy EUR ceiling must not authorize live calls"
    );

    // Invalid route rules fail closed and authorize nothing.
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env("SYNAPBENCH_ALLOW_LIVE_CALLS", "1")
        .env(
            "SYNAPBENCH_LIVE_ROUTES",
            "[{\"provider\":\"x\",\"account_id\":\"y\",\"mode\":\"api_key\"}]",
        )
        .output()
        .expect("run guard");
    assert!(out.status.success(), "invalid rules must stay denied");
    assert!(String::from_utf8_lossy(&out.stdout).contains("live_route_invalid"));

    // Valid routes without the opt-in flag authorize nothing.
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env_remove("SYNAPBENCH_ALLOW_LIVE_CALLS")
        .env("SYNAPBENCH_LIVE_ROUTES", routes)
        .output()
        .expect("run guard");
    assert!(out.status.success(), "opt-in flag is required");
    assert!(String::from_utf8_lossy(&out.stdout).contains("live_not_allowed"));

    // A fully authorized environment is rejected by the default-CI guard.
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env("SYNAPBENCH_ALLOW_LIVE_CALLS", "1")
        .env("SYNAPBENCH_LIVE_ROUTES", routes)
        .output()
        .expect("run guard");
    assert!(
        !out.status.success(),
        "authorized live calls must fail CI guard"
    );
}

#[test]
fn live_smoke_fixture_roundtrip_and_canary_gate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fixture_dir = dir.path().join("wp03-live");
    let out = run(&["live-smoke-fixture", "--dir", fixture_dir.to_str().unwrap()]);
    let value = json_stdout(&out);
    assert_eq!(value["ok"], true);
    assert_eq!(value["canary_absent"], true);
    assert_eq!(value["routes"], 4);
    assert_eq!(value["api_key_runs"], 5);
    assert_eq!(value["total_spent_usd"], 8.0);
    assert_eq!(value["checks"], 39);
    let ledger =
        std::fs::read_to_string(fixture_dir.join("live-smoke-ledger.json")).expect("ledger file");
    assert!(ledger.contains("2026-01-01"));
    assert!(!ledger.contains("CANARY_LIVE_SMOKE_KEY_WP03_9C4F"));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("CANARY_LIVE_SMOKE_KEY_WP03_9C4F"));

    // An existing ledger is not overwritten without --reset.
    let again = cli()
        .args(["live-smoke-fixture", "--dir", fixture_dir.to_str().unwrap()])
        .output()
        .expect("run fixture again");
    assert!(!again.status.success());
    let reset = run(&[
        "live-smoke-fixture",
        "--dir",
        fixture_dir.to_str().unwrap(),
        "--reset",
    ]);
    let value = json_stdout(&reset);
    assert_eq!(value["ok"], true);
}

#[test]
fn provider_fixture_roundtrip_and_canary_gate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fixture_dir = dir.path().join("wp03");
    let audit_db = fixture_dir.join("audit.db");
    let out = run(&[
        "provider-fixture",
        "--dir",
        fixture_dir.to_str().unwrap(),
        "--audit-db",
        audit_db.to_str().unwrap(),
    ]);
    let value = json_stdout(&out);
    assert_eq!(value["ok"], true);
    assert_eq!(value["adapters"], 11);
    assert_eq!(value["notifications"], 11);
    assert_eq!(value["dedup_notifications"], 0);
    assert_eq!(value["requests"], 11);
    assert_eq!(value["canary_findings"], 0);
    assert!(value["checks"].as_u64().unwrap() >= 15);
    assert!(value["audit_entries"].as_u64().unwrap() >= 10);

    let out = run(&["audit-verify", "--db", audit_db.to_str().unwrap()]);
    let value = json_stdout(&out);
    assert_eq!(value["valid"], true);

    let out = run(&[
        "scan-canaries",
        "--dir",
        fixture_dir.to_str().unwrap(),
        "--canary",
        "CANARY_PROVIDER_KEY_WP03_5E1A",
    ]);
    let value = json_stdout(&out);
    assert_eq!(value["clean"], true);
    assert_eq!(value["findings"].as_array().unwrap().len(), 0);

    let dirty = dir.path().join("dirty-provider");
    std::fs::create_dir_all(&dirty).unwrap();
    std::fs::write(
        dirty.join("leak.log"),
        "Authorization: Bearer CANARY_PROVIDER_KEY_WP03_5E1A",
    )
    .unwrap();
    let out = run(&[
        "scan-canaries",
        "--dir",
        dirty.to_str().unwrap(),
        "--canary",
        "CANARY_PROVIDER_KEY_WP03_5E1A",
    ]);
    assert!(
        !out.status.success(),
        "provider canary scan gate must fail closed"
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("leak.log"));
}

#[test]
fn security_fixture_audit_verify_and_canary_gate_roundtrip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fixture_dir = dir.path().join("wp02");
    let audit_db = fixture_dir.join("audit.db");
    let out = run(&[
        "security-fixture",
        "--dir",
        fixture_dir.to_str().unwrap(),
        "--audit-db",
        audit_db.to_str().unwrap(),
    ]);
    let value = json_stdout(&out);
    assert_eq!(value["ok"], true);
    assert_eq!(value["canary_findings"], 0);
    assert!(value["checks"].as_u64().unwrap() >= 10);

    let out = run(&["audit-verify", "--db", audit_db.to_str().unwrap()]);
    let value = json_stdout(&out);
    assert_eq!(value["valid"], true);
    assert!(value["entries"].as_u64().unwrap() >= 7);

    let runtime = fixture_dir.join("runtime");
    let out = run(&[
        "scan-canaries",
        "--dir",
        runtime.to_str().unwrap(),
        "--canary",
        "CANARY_SECRET_B_9C4E",
    ]);
    let value = json_stdout(&out);
    assert_eq!(value["clean"], true);
    assert_eq!(value["findings"].as_array().unwrap().len(), 0);

    // Negative gate check: a raw canary in a file fails the scan command.
    let dirty = dir.path().join("dirty");
    std::fs::create_dir_all(&dirty).unwrap();
    std::fs::write(dirty.join("leak.log"), "token CANARY_SECRET_B_9C4E").unwrap();
    let out = run(&[
        "scan-canaries",
        "--dir",
        dirty.to_str().unwrap(),
        "--canary",
        "CANARY_SECRET_B_9C4E",
    ]);
    assert!(!out.status.success(), "canary scan gate must fail closed");
    assert!(String::from_utf8_lossy(&out.stdout).contains("leak.log"));
}
