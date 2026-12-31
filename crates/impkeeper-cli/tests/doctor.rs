use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::redaction::Redactor;
use impkeeper_providers::capability::CapabilityRegistry;
use impkeeper_security::audit::{AuditAction, AuditInput, AuditLog};
use impkeeper_security::vault::MAX_VAULT_FILE_BYTES;
use impkeeper_storage::{Database, ExtensionInstallRequest, InstallTarget};
use rusqlite::{Connection, params};
use serde_json::Value;

const NOW: i64 = 1_767_225_600;

const CHECK_IDS: [&str; 17] = [
    "doctor.binary_version",
    "doctor.data_directory",
    "doctor.schema_migrations",
    "doctor.sqlite_integrity",
    "doctor.audit_chain",
    "doctor.live_call_guard",
    "doctor.canary_scan",
    "doctor.setup",
    "doctor.vault",
    "doctor.owner_auth",
    "doctor.provider_routes",
    "doctor.provider_consent",
    "doctor.emergency_stop",
    "doctor.extension_integrity",
    "doctor.fts5",
    "doctor.workers_mcp",
    "doctor.asset_compatibility",
];

fn doctor_cmd() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_impkeeper"));
    command
        .env_remove("IMPKEEPER_ALLOW_LIVE_CALLS")
        .env_remove("IMPKEEPER_LIVE_ROUTES")
        .env_remove("IMPKEEPER_COST_CEILING_EUR");
    command
}

fn run_doctor(db: &Path, extra: &[&str]) -> Output {
    doctor_cmd()
        .arg("doctor")
        .arg("--db")
        .arg(db)
        .args(extra)
        .output()
        .expect("run doctor")
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
}

fn migrated_db(dir: &Path) -> PathBuf {
    let path = dir.join("installation.sqlite");
    let clock = FixedClock::new(NOW);
    let mut db = Database::open(&path).expect("open database");
    db.migrate(&clock).expect("migrate database");
    path
}

fn append_audit_entries(db: &Path, count: usize) {
    let audit = AuditLog::open(db, Arc::new(FixedClock::new(NOW))).expect("open audit log");
    for index in 0..count {
        audit
            .append(AuditInput {
                project_id: Some("project-a".into()),
                actor: "runtime".into(),
                action: AuditAction::PolicyChange,
                target: format!("target-{index}"),
                outcome: "allowed".into(),
                detail: serde_json::json!({"n": index}),
            })
            .expect("append audit entry");
    }
}

fn snapshot(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            for entry in fs::read_dir(&path).expect("read_dir") {
                stack.push(entry.expect("entry").path());
            }
        } else if path.is_file() {
            files.push((path.clone(), fs::read(&path).expect("read file")));
        }
    }
    files.sort();
    files
}

fn report_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("json report")
}

fn check_by_id<'a>(report: &'a Value, id: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .expect("checks array")
        .iter()
        .find(|check| check["id"] == id)
        .unwrap_or_else(|| panic!("missing check {id}"))
}

#[test]
fn doctor_reports_unactivated_installation_human_and_json_and_stays_read_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    append_audit_entries(&db, 2);
    let before = snapshot(dir.path());

    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(0));
    let report = report_of(&out);
    assert_eq!(report["contract_version"], 1);
    assert_eq!(report["strict"], false);
    assert_eq!(report["passed"], true);
    let ids: Vec<&str> = report["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .map(|check| check["id"].as_str().expect("id"))
        .collect();
    assert_eq!(ids, CHECK_IDS);
    assert_eq!(report["summary"]["ok"], 10);
    assert_eq!(report["summary"]["info"], 6);
    assert_eq!(report["summary"]["warn"], 1);
    assert_eq!(report["summary"]["fail"], 0);

    assert_eq!(
        check_by_id(&report, "doctor.binary_version")["severity"],
        "ok"
    );
    assert_eq!(
        check_by_id(&report, "doctor.binary_version")["detail"]["contract_version"],
        1
    );
    let data = check_by_id(&report, "doctor.data_directory");
    assert_eq!(data["severity"], "ok");
    assert_eq!(data["detail"]["mode"], "0700");
    let schema = check_by_id(&report, "doctor.schema_migrations");
    assert_eq!(schema["severity"], "ok");
    assert_eq!(
        schema["detail"]["schema_version"],
        impkeeper_core::DB_SCHEMA_VERSION
    );
    assert_eq!(
        schema["detail"]["expected_schema_version"],
        impkeeper_core::DB_SCHEMA_VERSION
    );
    let integrity = check_by_id(&report, "doctor.sqlite_integrity");
    assert_eq!(integrity["severity"], "ok");
    assert_eq!(integrity["detail"]["quick_check"], "ok");
    let audit = check_by_id(&report, "doctor.audit_chain");
    assert_eq!(audit["severity"], "ok");
    assert_eq!(audit["detail"]["entries"], 2);
    assert_eq!(
        audit["detail"]["head_hash"].as_str().expect("head").len(),
        64
    );
    let live = check_by_id(&report, "doctor.live_call_guard");
    assert_eq!(live["severity"], "ok");
    assert_eq!(live["detail"]["live_calls_disabled"], true);
    assert_eq!(live["detail"]["label"], "live_not_allowed");
    let canary = check_by_id(&report, "doctor.canary_scan");
    assert_eq!(canary["severity"], "info");
    assert_eq!(canary["detail"]["canaries_configured"], 0);
    for check in report["checks"].as_array().expect("checks") {
        assert!(check["detail"].is_object(), "detail must be an object");
        match check["severity"].as_str().expect("severity") {
            "ok" | "info" => assert!(check.get("remediation").is_none(), "remediation omitted"),
            "warn" | "fail" => assert!(check["remediation"].is_string(), "remediation required"),
            other => panic!("unexpected severity {other}"),
        }
    }
    let json_stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(
        json_stdout.trim_end().lines().count(),
        1,
        "json report is one line"
    );
    assert!(
        json_stdout.starts_with(
            "{\"contract_version\":1,\"strict\":false,\"passed\":true,\"summary\":{\"ok\":10,\"info\":6,\"warn\":1,\"fail\":0},\"checks\":[{\"id\":\"doctor.binary_version\",\"severity\":\"ok\",\"message\":"
        ),
        "unexpected json key order: {json_stdout}"
    );
    assert!(json_stdout.contains(
        "{\"id\":\"doctor.audit_chain\",\"severity\":\"ok\",\"message\":\"audit hash chain verified (2 entries)\",\"detail\":{\"entries\":2,\"head_hash\":\""
    ));

    let out = run_doctor(&db, &[]);
    assert_eq!(out.status.code(), Some(0));
    let human = String::from_utf8_lossy(&out.stdout);
    assert!(human.starts_with("impkeeper doctor (contract v1)\n"));
    let lines: Vec<&str> = human.lines().collect();
    assert!(
        lines[1].starts_with("ok doctor.binary_version impkeeper "),
        "line format: {}",
        lines[1]
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.starts_with("ok doctor."))
            .count(),
        10
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.starts_with("info doctor.canary_scan "))
            .count(),
        1
    );
    assert!(human.contains("audit hash chain verified (2 entries)"));
    assert!(human.contains("summary: ok=10 info=6 warn=1 fail=0 strict=false passed"));
    assert!(!human.contains("ok   doctor"), "human lines are not padded");
    assert!(!human.trim_start().starts_with('{'));

    // Missing setup is a warning, so strict mode refuses.
    let out = run_doctor(&db, &["--strict"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("strict=true failed"));

    // Every doctor run left the data directory byte-identical.
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn missing_database_fails_read_only_and_is_not_created() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = dir.path().join("absent.sqlite");
    let before = snapshot(dir.path());

    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    assert_eq!(report["passed"], false);
    assert_eq!(report["summary"]["fail"], 11);
    let setup = check_by_id(&report, "doctor.setup");
    assert_eq!(setup["severity"], "warn");
    assert_eq!(setup["detail"]["state"], "not_started");
    assert_eq!(
        setup["detail"]["missing_steps"],
        serde_json::json!(impkeeper_storage::setup::SETUP_STEPS)
    );
    assert!(
        setup["message"]
            .as_str()
            .expect("message")
            .contains("setup.incomplete")
    );
    assert!(setup["remediation"].is_string());
    for id in [
        "doctor.schema_migrations",
        "doctor.sqlite_integrity",
        "doctor.audit_chain",
    ] {
        let check = check_by_id(&report, id);
        assert_eq!(check["severity"], "fail", "{id}");
        assert_eq!(check["detail"]["reason"], "missing", "{id}");
        assert!(
            check["remediation"]
                .as_str()
                .expect("remediation")
                .contains("impkeeper migrate --db"),
            "{id}"
        );
    }
    assert!(!db.exists(), "doctor must not create the database");
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn pending_migrations_fail_with_migrate_remediation() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let latest = impkeeper_storage::migrations::latest_version();
    let conn = Connection::open(&db).expect("open");
    conn.execute("DELETE FROM schema_migrations WHERE version = ?1", [latest])
        .expect("delete migration record");
    drop(conn);

    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let schema = check_by_id(&report, "doctor.schema_migrations");
    assert_eq!(schema["severity"], "fail");
    assert_eq!(schema["detail"]["schema_version"], latest - 1);
    assert_eq!(schema["detail"]["expected_schema_version"], latest);
    let pending = schema["detail"]["pending_migrations"]
        .as_array()
        .expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["version"], latest);
    assert_eq!(pending[0]["name"], "0051_telemetry_retention_schedule");
    assert!(
        schema["remediation"]
            .as_str()
            .expect("remediation")
            .contains("impkeeper migrate --db")
    );
    assert_eq!(
        check_by_id(&report, "doctor.sqlite_integrity")["severity"],
        "ok"
    );

    let out = run_doctor(&db, &["--strict"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("strict=true failed"));
}

#[test]
fn schema_newer_than_binary_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let latest = impkeeper_storage::migrations::latest_version();
    let conn = Connection::open(&db).expect("open");
    conn.execute(
        "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, '0034_future', ?2)",
        params![latest + 1, NOW],
    )
    .expect("insert future migration");
    drop(conn);

    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let schema = check_by_id(&report, "doctor.schema_migrations");
    assert_eq!(schema["severity"], "fail");
    assert_eq!(schema["detail"]["schema_version"], latest + 1);
    assert_eq!(schema["detail"]["expected_schema_version"], latest);
    assert!(
        schema["remediation"]
            .as_str()
            .expect("remediation")
            .contains("binary that supports schema version")
    );
}

#[test]
fn corrupt_database_fails_without_writing_or_echoing_contents() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = dir.path().join("corrupt.sqlite");
    let garbage = "NOT_A_SQLITE_FILE_CANARY_CONTENT_5512";
    fs::write(&db, garbage).expect("write garbage");
    let before = snapshot(dir.path());

    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let schema = check_by_id(&report, "doctor.schema_migrations");
    assert_eq!(schema["severity"], "fail");
    assert_eq!(schema["detail"]["reason"], "not_a_database");
    assert!(
        schema["remediation"]
            .as_str()
            .expect("remediation")
            .contains("backup")
    );
    assert_eq!(
        check_by_id(&report, "doctor.sqlite_integrity")["severity"],
        "fail"
    );
    assert_eq!(
        check_by_id(&report, "doctor.audit_chain")["severity"],
        "fail"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stdout.contains(garbage));
    assert!(!stderr.contains(garbage));
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn broken_audit_chain_fails_with_sequence_and_audit_verify_remediation() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    append_audit_entries(&db, 2);
    let conn = Connection::open(&db).expect("open");
    conn.execute_batch(
        "DROP TRIGGER audit_log_no_update;
         UPDATE audit_log SET outcome = 'tampered' WHERE seq = 1;",
    )
    .expect("tamper audit row");
    drop(conn);

    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let audit = check_by_id(&report, "doctor.audit_chain");
    assert_eq!(audit["severity"], "fail");
    assert_eq!(audit["detail"]["broken_at_seq"], 1);
    assert!(
        audit["message"]
            .as_str()
            .expect("message")
            .contains("seq 1")
    );
    assert!(
        audit["remediation"]
            .as_str()
            .expect("remediation")
            .contains("impkeeper audit-verify --db")
    );
    assert_eq!(report["passed"], false);
}

#[test]
fn authorized_live_calls_warn_and_strict_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let routes = r#"[{"provider":"deepseek","account_id":"deepseek-api","mode":"api_key","total":{"amount":10,"currency":"USD"},"per_run":{"amount":2,"currency":"USD"}}]"#;

    let run = |extra: &[&str]| -> Output {
        doctor_cmd()
            .arg("doctor")
            .arg("--db")
            .arg(&db)
            .args(extra)
            .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
            .env("IMPKEEPER_LIVE_ROUTES", routes)
            .output()
            .expect("run doctor")
    };

    let out = run(&["--json"]);
    assert_eq!(out.status.code(), Some(0));
    let report = report_of(&out);
    assert_eq!(report["passed"], true);
    let live = check_by_id(&report, "doctor.live_call_guard");
    assert_eq!(live["severity"], "warn");
    assert_eq!(live["detail"]["live_calls_disabled"], false);
    assert_eq!(live["detail"]["route_count"], 1);
    assert!(
        live["remediation"]
            .as_str()
            .expect("remediation")
            .contains("assert-live-calls-disabled")
    );
    assert_eq!(report["summary"]["warn"], 2);

    let out = run(&["--json", "--strict"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    assert_eq!(report["strict"], true);
    assert_eq!(report["passed"], false);
    assert_eq!(
        check_by_id(&report, "doctor.live_call_guard")["severity"],
        "warn"
    );

    let out = run(&["--strict"]);
    assert_eq!(out.status.code(), Some(1));
    let human = String::from_utf8_lossy(&out.stdout);
    assert!(human.contains("warn doctor.live_call_guard"));
    assert!(human.contains("remediation: unset `IMPKEEPER_ALLOW_LIVE_CALLS`"));
    assert!(human.contains("strict=true failed"));
}

#[test]
fn wide_data_directory_permissions_warn_and_strict_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let data_dir = dir.path().join("data");
    fs::create_dir(&data_dir).expect("create data dir");
    set_mode(&data_dir, 0o755);
    let data_arg = data_dir.to_str().expect("data path");

    let out = run_doctor(&db, &["--json", "--data-dir", data_arg]);
    assert_eq!(out.status.code(), Some(0));
    let report = report_of(&out);
    let data = check_by_id(&report, "doctor.data_directory");
    assert_eq!(data["severity"], "warn");
    assert_eq!(data["detail"]["mode"], "0755");
    assert!(
        data["remediation"]
            .as_str()
            .expect("remediation")
            .starts_with("chmod 700 ")
    );

    let out = run_doctor(&db, &["--json", "--data-dir", data_arg, "--strict"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(report_of(&out)["passed"], false);
}

#[test]
fn canary_scan_finds_value_never_echoes_it_and_stays_read_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    append_audit_entries(&db, 1);
    let canary = "CANARY_DOCTOR_LEAK_7F3A";
    let leak_path = dir.path().join("leak.log");
    fs::write(&leak_path, format!("token={canary} trailing")).expect("write leak");
    let before = snapshot(dir.path());

    let out = run_doctor(&db, &["--json", "--canary", canary]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stdout.contains(canary));
    assert!(!stderr.contains(canary));
    let report: Value = serde_json::from_slice(&out.stdout).expect("json report");
    let canary_check = check_by_id(&report, "doctor.canary_scan");
    assert_eq!(canary_check["severity"], "fail");
    assert_eq!(canary_check["detail"]["canaries_configured"], 1);
    let findings = canary_check["detail"]["findings"]
        .as_array()
        .expect("findings");
    assert_eq!(findings.len(), 1);
    assert!(findings[0].as_str().expect("finding").ends_with("leak.log"));
    assert!(
        canary_check["remediation"]
            .as_str()
            .expect("remediation")
            .contains("rotate")
    );
    assert!(
        canary_check["detail"]["files_scanned"]
            .as_u64()
            .expect("count")
            >= 1
    );
    assert_eq!(snapshot(dir.path()), before);

    let out = run_doctor(&db, &["--canary", canary]);
    assert_eq!(out.status.code(), Some(1));
    let human = String::from_utf8_lossy(&out.stdout);
    assert!(!human.contains(canary));
    assert!(human.contains("doctor.canary_scan"));
    assert!(human.contains("remediation: remove the listed files"));
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn configured_clean_canary_scan_reports_ok() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());

    let out = run_doctor(&db, &["--json", "--canary", "CANARY_NOT_PRESENT_12345"]);
    assert_eq!(out.status.code(), Some(0));
    let report = report_of(&out);
    let canary_check = check_by_id(&report, "doctor.canary_scan");
    assert_eq!(canary_check["severity"], "ok");
    assert_eq!(canary_check["detail"]["canaries_configured"], 1);
    assert_eq!(canary_check["detail"]["findings"], serde_json::json!([]));
    assert!(
        canary_check["detail"]["files_scanned"]
            .as_u64()
            .expect("count")
            >= 1
    );
    assert_eq!(report["passed"], true);
}

#[test]
fn invalid_canary_configuration_fails_without_echoing_the_value() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let oversized = format!("CANARY_{}", "X".repeat(300));

    let out = run_doctor(&db, &["--json", "--canary", &oversized]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stdout.contains(&oversized));
    assert!(!stderr.contains(&oversized));
    let report: Value = serde_json::from_slice(&out.stdout).expect("json report");
    let canary_check = check_by_id(&report, "doctor.canary_scan");
    assert_eq!(canary_check["severity"], "fail");
    assert_eq!(canary_check["detail"]["reason"], "canary_invalid");
    assert!(
        canary_check["remediation"]
            .as_str()
            .expect("remediation")
            .contains("--canary")
    );
}

#[test]
fn pending_wal_is_inspected_through_a_snapshot_without_touching_the_installation() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    // Keep an open writer connection so the committed audit entry stays in -wal.
    let audit = AuditLog::open(&db, Arc::new(FixedClock::new(NOW))).expect("open audit log");
    audit
        .append(AuditInput {
            project_id: Some("project-a".into()),
            actor: "runtime".into(),
            action: AuditAction::PolicyChange,
            target: "wal-only".into(),
            outcome: "allowed".into(),
            detail: serde_json::json!({"wal": true}),
        })
        .expect("append audit entry");
    let wal_path = PathBuf::from(format!("{}-wal", db.display()));
    assert!(
        fs::metadata(&wal_path)
            .map(|meta| meta.len() > 0)
            .unwrap_or(false),
        "writer must leave a pending WAL"
    );
    let before = snapshot(dir.path());

    let out = run_doctor(&db, &["--json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report = report_of(&out);
    let chain = check_by_id(&report, "doctor.audit_chain");
    assert_eq!(chain["severity"], "ok");
    assert_eq!(chain["detail"]["entries"], 1);
    assert_eq!(
        check_by_id(&report, "doctor.schema_migrations")["severity"],
        "ok"
    );
    assert_eq!(snapshot(dir.path()), before);
    drop(audit);
}

#[test]
fn doctor_rejects_fix_and_live_flags() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    for flag in ["--fix", "--live"] {
        let out = doctor_cmd()
            .arg("doctor")
            .arg("--db")
            .arg(&db)
            .arg(flag)
            .output()
            .expect("run doctor");
        assert!(
            !out.status.success(),
            "{flag} must not be accepted by the read-only doctor"
        );
    }
}

#[test]
fn empty_database_without_schema_migrations_table_fails_with_pending_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = dir.path().join("empty.sqlite");
    Connection::open(&db).expect("create empty sqlite database");
    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let schema = check_by_id(&report, "doctor.schema_migrations");
    assert_eq!(schema["severity"], "fail");
    assert_eq!(schema["detail"]["schema_version"], 0);
    assert_eq!(
        schema["detail"]["pending_migrations"]
            .as_array()
            .expect("pending")
            .len(),
        impkeeper_storage::MIGRATIONS.len()
    );
    assert!(
        schema["remediation"]
            .as_str()
            .expect("remediation")
            .contains("impkeeper migrate --db")
    );
    let audit = check_by_id(&report, "doctor.audit_chain");
    assert_eq!(audit["severity"], "fail");
    assert_eq!(audit["detail"]["reason"], "table_missing");
}

#[test]
fn gap_in_schema_migrations_is_reported_as_pending() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let conn = Connection::open(&db).expect("open");
    conn.execute("DELETE FROM schema_migrations WHERE version = 10", [])
        .expect("delete gap row");
    drop(conn);
    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let schema = check_by_id(&report, "doctor.schema_migrations");
    assert_eq!(schema["severity"], "fail");
    assert_eq!(
        schema["detail"]["schema_version"],
        impkeeper_storage::migrations::latest_version()
    );
    let pending = schema["detail"]["pending_migrations"]
        .as_array()
        .expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["version"], 10);
    assert_eq!(pending[0]["name"], "0010_loop_detection");
}

#[test]
fn missing_audit_log_table_fails_with_migrate_remediation() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let conn = Connection::open(&db).expect("open");
    conn.execute_batch("DROP TABLE audit_log;")
        .expect("drop audit_log table");
    drop(conn);
    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let audit = check_by_id(&report, "doctor.audit_chain");
    assert_eq!(audit["severity"], "fail");
    assert_eq!(audit["detail"]["reason"], "table_missing");
    assert!(
        audit["remediation"]
            .as_str()
            .expect("remediation")
            .contains("impkeeper migrate --db")
    );
}

#[test]
fn data_directory_failure_branches() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let missing = dir.path().join("missing-dir");
    let out = run_doctor(
        &db,
        &[
            "--json",
            "--data-dir",
            missing.to_str().expect("path"),
            "--canary",
            "CANARY_X_12345",
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let data = check_by_id(&report, "doctor.data_directory");
    assert_eq!(data["severity"], "fail");
    assert_eq!(data["detail"]["exists"], false);
    let canary = check_by_id(&report, "doctor.canary_scan");
    assert_eq!(canary["severity"], "fail");
    assert_eq!(canary["detail"]["reason"], "data_directory_missing");

    let not_dir = dir.path().join("not-a-dir");
    fs::write(&not_dir, "x").expect("write file");
    let out = run_doctor(
        &db,
        &["--json", "--data-dir", not_dir.to_str().expect("path")],
    );
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let data = check_by_id(&report, "doctor.data_directory");
    assert_eq!(data["severity"], "fail");
    assert_eq!(data["detail"]["exists"], true);
    assert!(
        data["message"]
            .as_str()
            .expect("message")
            .contains("not a directory")
    );
}

#[test]
fn canary_scan_unreadable_data_directory_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let locked = dir.path().join("locked");
    fs::create_dir(&locked).expect("create dir");
    set_mode(&locked, 0o000);
    let out = run_doctor(
        &db,
        &[
            "--json",
            "--data-dir",
            locked.to_str().expect("path"),
            "--canary",
            "CANARY_X_12345",
        ],
    );
    set_mode(&locked, 0o700);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let canary = check_by_id(&report, "doctor.canary_scan");
    assert_eq!(canary["severity"], "fail");
    assert_eq!(canary["detail"]["reason"], "scan_unreadable");
}

#[test]
fn canary_scan_resolves_symlinked_data_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db_dir = dir.path().join("installation");
    fs::create_dir(&db_dir).expect("create db dir");
    set_mode(&db_dir, 0o700);
    let db = migrated_db(&db_dir);
    let target = dir.path().join("real-data");
    fs::create_dir(&target).expect("create target");
    set_mode(&target, 0o700);
    let canary = "CANARY_DIR_777";
    fs::write(target.join("leak.log"), format!("token={canary}")).expect("write leak");
    let link = dir.path().join("linkdata");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    let before = snapshot(dir.path());
    let out = run_doctor(
        &db,
        &[
            "--json",
            "--data-dir",
            link.to_str().expect("link"),
            "--canary",
            canary,
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let canary_check = check_by_id(&report, "doctor.canary_scan");
    assert_eq!(canary_check["severity"], "fail");
    let findings = canary_check["detail"]["findings"]
        .as_array()
        .expect("findings");
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0]
            .as_str()
            .expect("finding")
            .ends_with("real-data/leak.log")
    );
    assert!(
        canary_check["detail"]["files_scanned"]
            .as_u64()
            .expect("count")
            >= 1
    );
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn symlinked_database_with_pending_wal_reads_the_snapshot() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let writer = Connection::open(&db).expect("open writer");
    writer
        .execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
        .expect("configure wal writer");
    let latest = impkeeper_storage::migrations::latest_version();
    writer
        .execute("DELETE FROM schema_migrations WHERE version = ?1", [latest])
        .expect("delete latest row in wal");
    let wal_path = PathBuf::from(format!("{}-wal", db.display()));
    assert!(
        fs::metadata(&wal_path)
            .map(|meta| meta.len() > 0)
            .unwrap_or(false),
        "writer must leave a pending WAL"
    );
    let link = dir.path().join("link.sqlite");
    std::os::unix::fs::symlink(&db, &link).expect("symlink db");
    let before = snapshot(dir.path());

    let out = run_doctor(&link, &["--json"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report = report_of(&out);
    let schema = check_by_id(&report, "doctor.schema_migrations");
    assert_eq!(schema["severity"], "fail");
    assert_eq!(schema["detail"]["schema_version"], latest - 1);
    assert_eq!(schema["detail"]["pending_migrations"][0]["version"], latest);
    assert_eq!(snapshot(dir.path()), before);
    drop(writer);
}

#[test]
fn snapshot_never_uses_tempdir_inside_data_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let writer = Connection::open(&db).expect("open writer");
    writer
        .execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
        .expect("configure wal writer");
    let latest = impkeeper_storage::migrations::latest_version();
    writer
        .execute("DELETE FROM schema_migrations WHERE version = ?1", [latest])
        .expect("delete latest row in wal");
    let canary = "CANARY_WAL_ONLY_919";
    let leak = dir.path().join("leak.log");
    fs::write(&leak, format!("token={canary}")).expect("write leak");
    let before = snapshot(dir.path());

    let out = doctor_cmd()
        .arg("doctor")
        .arg("--db")
        .arg(&db)
        .arg("--json")
        .arg("--canary")
        .arg(canary)
        .env("TMPDIR", dir.path())
        .output()
        .expect("run doctor");
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let canary_check = check_by_id(&report, "doctor.canary_scan");
    let findings = canary_check["detail"]["findings"]
        .as_array()
        .expect("findings");
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(findings[0].as_str().expect("finding").ends_with("leak.log"));
    assert!(
        !findings
            .iter()
            .any(|path| path.as_str().expect("path").contains("snapshot.sqlite"))
    );
    assert_eq!(snapshot(dir.path()), before);
    drop(writer);
}

#[test]
fn non_empty_journal_uses_the_snapshot_without_touching_the_installation() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let journal = PathBuf::from(format!("{}-journal", db.display()));
    fs::write(&journal, b"not a valid rollback journal").expect("write journal");
    let before = snapshot(dir.path());
    let out = run_doctor(&db, &["--json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report = report_of(&out);
    assert_eq!(
        check_by_id(&report, "doctor.schema_migrations")["severity"],
        "ok"
    );
    assert_eq!(
        check_by_id(&report, "doctor.sqlite_integrity")["severity"],
        "ok"
    );
    assert_eq!(check_by_id(&report, "doctor.audit_chain")["severity"], "ok");
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn canary_configuration_bounds_are_enforced() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let out = doctor_cmd()
        .arg("doctor")
        .arg("--db")
        .arg(&db)
        .arg("--json")
        .args(["--canary", ""])
        .output()
        .expect("run doctor");
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    assert_eq!(
        check_by_id(&report, "doctor.canary_scan")["detail"]["reason"],
        "canary_invalid"
    );

    let mut command = doctor_cmd();
    command.arg("doctor").arg("--db").arg(&db).arg("--json");
    for index in 0..17 {
        command
            .arg("--canary")
            .arg(format!("CANARY_LIMIT_{index:02}_VAL"));
    }
    let out = command.output().expect("run doctor");
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let canary = check_by_id(&report, "doctor.canary_scan");
    assert_eq!(canary["detail"]["reason"], "canary_invalid");
    assert_eq!(canary["detail"]["canaries_configured"], 17);
}

#[test]
fn sqlite_integrity_reports_quick_check_problem_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let conn = Connection::open(&db).expect("open");
    let root: i64 = conn
        .query_row(
            "SELECT rootpage FROM sqlite_master WHERE type = 'index' AND rootpage > 0 ORDER BY rootpage DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("index root page");
    let page_size: i64 = conn
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .expect("page size");
    drop(conn);
    let offset = ((root - 1) * page_size) as usize;
    let mut bytes = fs::read(&db).expect("read db");
    bytes[offset..offset + 8].copy_from_slice(&[0xff; 8]);
    let corrupt = dir.path().join("corrupt-index.sqlite");
    fs::write(&corrupt, bytes).expect("write corrupt db");

    let out = run_doctor(&corrupt, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let integrity = check_by_id(&report, "doctor.sqlite_integrity");
    assert_eq!(integrity["severity"], "fail");
    assert_eq!(integrity["detail"]["quick_check"], "problems");
    assert!(
        !integrity["detail"]["rows"]
            .as_array()
            .expect("rows")
            .is_empty()
    );
    assert!(integrity["detail"]["row_count"].as_u64().expect("count") >= 1);
    assert!(
        integrity["remediation"]
            .as_str()
            .expect("remediation")
            .contains("impkeeper audit-verify --db")
    );
}

#[test]
fn non_utf8_database_path_is_supported() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = dir
        .path()
        .join(OsString::from_vec(b"db_\xff.sqlite".to_vec()));
    let clock = FixedClock::new(NOW);
    let mut database = Database::open(&db).expect("open database");
    database.migrate(&clock).expect("migrate");
    drop(database);
    let out = run_doctor(&db, &["--json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report = report_of(&out);
    assert_eq!(
        check_by_id(&report, "doctor.schema_migrations")["severity"],
        "ok"
    );
    assert_eq!(
        check_by_id(&report, "doctor.sqlite_integrity")["severity"],
        "ok"
    );
    assert_eq!(check_by_id(&report, "doctor.audit_chain")["severity"], "ok");
}

#[test]
fn setup_check_reports_partial_and_activated_records_read_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let setup = |args: &[&str]| {
        let before = snapshot(dir.path());
        let out = run_doctor(&db, args);
        assert_eq!(snapshot(dir.path()), before);
        (
            out.status.code(),
            check_by_id(&report_of(&out), "doctor.setup").clone(),
        )
    };

    let (code, check) = setup(&["--json"]);
    assert_eq!(code, Some(0));
    assert_eq!(check["severity"], "warn");
    assert_eq!(check["detail"]["state"], "not_started");

    let record = |step: &str| {
        impkeeper_storage::db::Database::open(&db)
            .expect("open")
            .complete_setup_step(step, &serde_json::json!({}), NOW)
            .expect("step");
    };
    record("deployment_mode");
    let (code, check) = setup(&["--json"]);
    assert_eq!(code, Some(0));
    assert_eq!(check["severity"], "warn");
    assert!(
        check["message"]
            .as_str()
            .expect("message")
            .starts_with("setup.incomplete")
    );
    assert_eq!(
        check["detail"]["missing_steps"],
        serde_json::json!([
            "owner_authentication",
            "vault",
            "agent_profiles",
            "projects"
        ])
    );
    assert_eq!(setup(&["--json", "--strict"]).0, Some(1));

    for step in [
        "owner_authentication",
        "vault",
        "agent_profiles",
        "projects",
    ] {
        record(step);
    }
    // Every step recorded is still incomplete until activation.
    // The empty step details of this record fail the file checks, so only the
    // setup finding is asserted here.
    assert_eq!(setup(&["--json"]).1["severity"], "warn");
    impkeeper_storage::db::Database::open(&db)
        .expect("open")
        .activate_setup(NOW)
        .expect("activate");
    let (_, check) = setup(&["--json", "--strict"]);
    assert_eq!(check["severity"], "ok");

    rusqlite::Connection::open(&db)
        .expect("open")
        .execute_batch("DROP TABLE setup_steps")
        .expect("drop");
    let (code, check) = setup(&["--json"]);
    assert_eq!(code, Some(1));
    assert_eq!(check["severity"], "fail");
    // The checks that need the recorded details fail closed with it.
    let report = report_of(&run_doctor(&db, &["--json"]));
    for id in &INSTALLATION_IDS[..4] {
        let check = check_by_id(&report, id);
        assert_eq!(check["severity"], "fail", "{id}");
        assert_eq!(check["detail"]["reason"], "unreadable", "{id}");
    }
}

const OWNER_TOKEN_CANARY: &str = "canary-owner-token-4f1d9a2b7c6e8d30";
const PASSPHRASE_CANARY: &str = "canary-passphrase-91be33d0aa";
const PROVIDER_KEY_CANARY: &str = "canary-provider-key-77aa01";

const SETUP_MANIFEST: &str = r#"version = 1
deployment_mode = "headless"
activate = true

[owner_authentication]
enrollment_token_file = "owner.token"

[vault]
file = "vault.bin"
passphrase_file = "vault.pass"
unlock_mode = "manual"

[[agent_profiles]]
name = "Helper"

[[projects]]
name = "App"
root = "app"
policy_preset = "standard"
agent_profile = "helper"

[provider]
base_url = "https://api.example.com/v1"
model = "fixture-model"
model_version = "1"
account_id = "account-a"
project = "app"
credential_file = "provider.key"
consent = true
"#;

const INSTALLATION_IDS: [&str; 5] = [
    "doctor.vault",
    "doctor.owner_auth",
    "doctor.provider_routes",
    "doctor.provider_consent",
    "doctor.emergency_stop",
];

fn owner_file(path: &Path, content: &str) {
    fs::write(path, content).expect("write");
    set_mode(path, 0o600);
}

/// An activated installation with a provider route, made by the real `setup`.
fn activated_installation() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    owner_file(&dir.path().join("vault.pass"), PASSPHRASE_CANARY);
    owner_file(&dir.path().join("provider.key"), PROVIDER_KEY_CANARY);
    fs::write(dir.path().join("setup.toml"), SETUP_MANIFEST).expect("manifest");
    let db = dir.path().join("state.db");
    let out = doctor_cmd()
        .current_dir(dir.path())
        .args(["setup", "--manifest", "setup.toml"])
        .arg("--db")
        .arg(&db)
        .args(["--audit-db", "audit.db"])
        .output()
        .expect("run setup");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // A token of our own, so its absence from the output can be asserted.
    owner_file(&dir.path().join("owner.token"), OWNER_TOKEN_CANARY);
    (dir, db)
}

/// One JSON run that must leave the installation untouched and echo no secret,
/// with and without `--strict` agreeing with the severities.
fn inspect(dir: &Path, db: &Path) -> (Option<i32>, Value) {
    let before = snapshot(dir);
    let out = run_doctor(db, &["--json"]);
    let strict = run_doctor(db, &["--json", "--strict"]);
    let human = run_doctor(db, &[]);
    assert_eq!(snapshot(dir), before, "doctor changed the data directory");
    for output in [&out, &strict, &human] {
        for stream in [&output.stdout, &output.stderr] {
            let text = String::from_utf8_lossy(stream);
            for canary in [OWNER_TOKEN_CANARY, PASSPHRASE_CANARY, PROVIDER_KEY_CANARY] {
                assert!(!text.contains(canary), "secret echoed: {text}");
            }
        }
    }
    let report = report_of(&out);
    let failed = report["summary"]["fail"] != 0;
    let warned = report["summary"]["warn"] != 0;
    assert_eq!(out.status.code(), Some(i32::from(failed)));
    assert_eq!(human.status.code(), out.status.code());
    assert_eq!(strict.status.code(), Some(i32::from(failed || warned)));
    let text = String::from_utf8_lossy(&human.stdout);
    for check in report["checks"].as_array().expect("checks") {
        let line = format!(
            "{} {} {}",
            check["severity"].as_str().expect("severity"),
            check["id"].as_str().expect("id"),
            check["message"].as_str().expect("message")
        );
        assert!(text.contains(&line), "human output lacks {line}");
    }
    (out.status.code(), report)
}

fn assert_finding(report: &Value, id: &str, severity: &str, issue: &str) {
    let check = check_by_id(report, id);
    assert_eq!(check["severity"], severity, "{check}");
    assert!(
        check["detail"]["issues"]
            .as_array()
            .expect("issues")
            .iter()
            .any(|found| found == issue),
        "{check}"
    );
    assert_eq!(
        check["remediation"].is_string(),
        matches!(severity, "warn" | "fail"),
        "{check}"
    );
}

#[test]
fn installation_checks_report_not_recorded_without_a_setup_record() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0));
    for id in &INSTALLATION_IDS[..4] {
        let check = check_by_id(&report, id);
        assert_eq!(check["severity"], "info", "{id}");
        assert_eq!(check["detail"]["state"], "not_recorded", "{id}");
    }
    let stop = check_by_id(&report, "doctor.emergency_stop");
    assert_eq!(stop["severity"], "ok");
    assert_eq!(stop["detail"]["state"], "released");
}

#[test]
fn installation_checks_pass_on_an_activated_setup() {
    let (dir, db) = activated_installation();
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0));
    assert_eq!(report["summary"]["warn"], 0, "{report}");
    for id in INSTALLATION_IDS {
        assert_eq!(check_by_id(&report, id)["severity"], "ok", "{id}: {report}");
    }
    assert_eq!(
        check_by_id(&report, "doctor.vault")["detail"]["mode"],
        "0600"
    );
    let consent = check_by_id(&report, "doctor.provider_consent");
    assert_eq!(consent["detail"]["models"], 1);
    assert_eq!(consent["detail"]["consented"], 1);
}

#[test]
fn vault_and_owner_auth_report_unsafe_missing_and_unreadable_files() {
    let (dir, db) = activated_installation();
    let vault = dir.path().join("vault.bin");
    let pass = dir.path().join("vault.pass");
    let token = dir.path().join("owner.token");

    set_mode(&vault, 0o640);
    set_mode(&token, 0o640);
    set_mode(&pass, 0o640);
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    assert_finding(&report, "doctor.vault", "fail", "permissions");
    assert_finding(
        &report,
        "doctor.vault",
        "fail",
        "passphrase_file_permissions",
    );
    assert_finding(&report, "doctor.owner_auth", "warn", "permissions");

    set_mode(&vault, 0o600);
    set_mode(&token, 0o600);
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0), "a passphrase finding alone only warns");
    assert_finding(
        &report,
        "doctor.vault",
        "warn",
        "passphrase_file_permissions",
    );
    set_mode(&pass, 0o600);

    let alias = dir.path().join("pass.alias");
    fs::hard_link(&pass, &alias).expect("link");
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(&report, "doctor.vault", "warn", "passphrase_file_hard_link");
    fs::remove_file(&alias).expect("unlink");

    owner_file(&pass, &"p".repeat(5000));
    let report = report_of(&run_doctor(&db, &["--json"]));
    assert_finding(&report, "doctor.vault", "warn", "passphrase_file_size");
    owner_file(&pass, PASSPHRASE_CANARY);

    // Not through `inspect`, whose snapshot cannot read these files.
    for mode in [0o000, 0o200] {
        set_mode(&pass, mode);
        let report = report_of(&run_doctor(&db, &["--json"]));
        assert_finding(
            &report,
            "doctor.vault",
            "warn",
            "passphrase_file_not_readable",
        );
        assert_finding(
            &report,
            "doctor.provider_routes",
            "fail",
            "vault_passphrase_file",
        );
    }
    set_mode(&pass, 0o600);

    fs::remove_file(&pass).expect("remove passphrase");
    fs::create_dir(&pass).expect("passphrase directory");
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(
        &report,
        "doctor.vault",
        "warn",
        "passphrase_file_not_a_readable_file",
    );
    fs::remove_dir(&pass).expect("remove directory");
    owner_file(&pass, PASSPHRASE_CANARY);

    fs::hard_link(&token, dir.path().join("token.alias")).expect("link");
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(&report, "doctor.owner_auth", "warn", "hard_link");
    fs::remove_file(dir.path().join("token.alias")).expect("unlink");

    let original = fs::read(&vault).expect("vault");
    fs::OpenOptions::new()
        .write(true)
        .open(&vault)
        .expect("open vault")
        .set_len(MAX_VAULT_FILE_BYTES + 1)
        .expect("sparse vault");
    let report = report_of(&run_doctor(&db, &["--json"]));
    assert_finding(&report, "doctor.vault", "fail", "size");
    fs::write(&vault, original).expect("restore vault");

    fs::hard_link(&vault, dir.path().join("vault.alias")).expect("link");
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(&report, "doctor.vault", "fail", "hard_link");
    fs::remove_file(dir.path().join("vault.alias")).expect("unlink");

    set_mode(dir.path(), 0o720);
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(&report, "doctor.vault", "fail", "parent_untrusted");
    set_mode(dir.path(), 0o700);

    // Not through `inspect`, whose snapshot cannot read this file either.
    set_mode(&token, 0o200);
    let report = report_of(&run_doctor(&db, &["--json"]));
    assert_finding(&report, "doctor.owner_auth", "fail", "not_readable");
    set_mode(&token, 0o600);

    fs::write(&token, "short").expect("short token");
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(&report, "doctor.owner_auth", "fail", "size");

    fs::remove_file(&token).expect("remove token");
    fs::remove_file(&pass).expect("remove passphrase");
    let (code, report) = inspect(dir.path(), &db);
    assert_finding(&report, "doctor.owner_auth", "warn", "missing");
    assert_finding(&report, "doctor.vault", "info", "passphrase_file_absent");
    // The route names the passphrase file, so the route check fails.
    assert_eq!(code, Some(1));

    std::os::unix::fs::symlink(&vault, &token).expect("symlink");
    fs::rename(&vault, dir.path().join("vault.moved")).expect("move vault");
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(&report, "doctor.owner_auth", "fail", "not_a_readable_file");
    assert_finding(&report, "doctor.vault", "fail", "missing");
}

#[test]
fn provider_route_and_consent_report_missing_invalid_and_declined_state() {
    let (dir, db) = activated_installation();
    let route = dir.path().join("state.db.provider-route.json");
    let registry = dir.path().join("state.db.provider-capability.sqlite");
    let original = fs::read_to_string(&route).expect("route");

    set_mode(&route, 0o640);
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0));
    assert_finding(&report, "doctor.provider_routes", "warn", "permissions");
    set_mode(&route, 0o600);

    // The writable opener the remediation relies on keeps the registry readable.
    drop(CapabilityRegistry::open(&registry, Arc::new(FixedClock::new(NOW))).expect("registry"));
    let (_, report) = inspect(dir.path(), &db);
    assert_eq!(
        check_by_id(&report, "doctor.provider_consent")["severity"],
        "ok"
    );

    let mut with_ca: Value = serde_json::from_str(&original).expect("route json");
    let ca = dir.path().join("ca.pem");
    with_ca["ca_certificate_file"] = ca.to_str().expect("path").into();
    owner_file(&route, &with_ca.to_string());
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(
        &report,
        "doctor.provider_routes",
        "fail",
        "ca_certificate_file",
    );
    owner_file(&ca, "fixture");
    set_mode(&ca, 0o200);
    let report = report_of(&run_doctor(&db, &["--json"]));
    assert_finding(
        &report,
        "doctor.provider_routes",
        "fail",
        "ca_certificate_file",
    );
    fs::remove_file(&ca).expect("remove ca");
    owner_file(&route, &original);

    let grants = dir.path().join("state.db.provider-grants.sqlite");
    fs::rename(&registry, dir.path().join("registry.moved")).expect("move registry");
    fs::remove_file(&grants).expect("remove grants");
    fs::create_dir(&grants).expect("grants directory");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    assert_finding(&report, "doctor.provider_routes", "fail", "capability_db");
    assert_finding(
        &report,
        "doctor.provider_routes",
        "fail",
        "grant_store_file",
    );
    let consent = check_by_id(&report, "doctor.provider_consent");
    assert_eq!(consent["severity"], "fail");
    assert_eq!(consent["detail"]["reason"], "registry_unreadable");
    assert!(!registry.exists(), "doctor must not create the registry");
    fs::rename(dir.path().join("registry.moved"), &registry).expect("restore");
    fs::remove_dir(&grants).expect("remove directory");

    // Every failover model needs its own consent.
    let mut failover: Value = serde_json::from_str(&original).expect("route json");
    failover["version"] = 2.into();
    failover["failover"] = serde_json::json!({
        "paid_fallback_authorized": false,
        "routes": [{
            "base_url": "https://api.example.com/v1",
            "model": "fixture-model",
            "model_version": "1",
            "account_id": "account-b",
            "credential_ref": "other",
            "fallback_billed": false,
        }],
    });
    owner_file(&route, &failover.to_string());
    let (_, report) = inspect(dir.path(), &db);
    assert_eq!(
        check_by_id(&report, "doctor.provider_routes")["severity"],
        "ok"
    );
    let consent = check_by_id(&report, "doctor.provider_consent");
    assert_eq!(consent["detail"]["models"], 2, "{consent}");
    assert_eq!(consent["detail"]["consented"], 1, "{consent}");

    owner_file(&route, &original);

    Connection::open(&registry)
        .expect("open registry")
        .execute("UPDATE model_consent SET decision = 'declined'", [])
        .expect("decline");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0));
    let consent = check_by_id(&report, "doctor.provider_consent");
    assert_eq!(consent["severity"], "warn");
    assert_eq!(consent["detail"]["consented"], 0);
    assert!(
        consent["remediation"]
            .as_str()
            .expect("remediation")
            .contains("provider-consent list")
    );

    Connection::open(&registry)
        .expect("open registry")
        .execute(
            "DELETE FROM schema_migrations
             WHERE version = (SELECT MAX(version) FROM schema_migrations)",
            [],
        )
        .expect("age registry");
    let (_, report) = inspect(dir.path(), &db);
    let consent = check_by_id(&report, "doctor.provider_consent");
    assert_eq!(consent["severity"], "warn");
    assert_eq!(consent["detail"]["reason"], "registry_schema");
    // `impkeeper migrate` would switch the registry to WAL and break the check.
    let remediation = consent["remediation"].as_str().expect("remediation");
    assert!(!remediation.contains("migrate"), "{remediation}");
    assert!(remediation.contains("--provider-route"), "{remediation}");

    owner_file(&route, "{\"version\": 1}");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    assert_finding(&report, "doctor.provider_routes", "fail", "route_invalid");
    assert_eq!(
        check_by_id(&report, "doctor.provider_consent")["detail"]["reason"],
        "route_unreadable"
    );

    // Two route fields naming one file.
    owner_file(&route, &original.replace("audit.db", "state.db"));
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(
        &report,
        "doctor.provider_routes",
        "fail",
        "paths_not_distinct",
    );

    fs::remove_file(&route).expect("remove route");
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(&report, "doctor.provider_routes", "fail", "missing");
}

#[test]
fn emergency_stop_check_reports_active_old_schema_and_broken_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    Database::open(&db)
        .expect("open")
        .activate_emergency_stop("owner", &FixedClock::new(NOW))
        .expect("activate");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0));
    let stop = check_by_id(&report, "doctor.emergency_stop");
    assert_eq!(stop["severity"], "warn");
    assert_eq!(stop["detail"]["state"], "active");
    assert_eq!(stop["detail"]["stop_epoch"], 1);
    assert!(stop["remediation"].is_string());

    let sql = |statement: &str| {
        Connection::open(&db)
            .expect("open")
            .execute_batch(statement)
            .expect("sql");
    };
    sql("PRAGMA ignore_check_constraints = ON; UPDATE emergency_stop_state SET active = 7");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    let stop = check_by_id(&report, "doctor.emergency_stop");
    assert_eq!(stop["severity"], "fail");
    assert_eq!(stop["detail"]["reason"], "unreadable");

    sql("DROP TABLE emergency_stop_state");
    let (_, report) = inspect(dir.path(), &db);
    let stop = check_by_id(&report, "doctor.emergency_stop");
    assert_eq!(stop["severity"], "fail");
    assert_eq!(stop["detail"]["reason"], "table_missing");

    sql("DELETE FROM schema_migrations WHERE version >= 12");
    let (_, report) = inspect(dir.path(), &db);
    let stop = check_by_id(&report, "doctor.emergency_stop");
    assert_eq!(stop["severity"], "warn");
    assert_eq!(stop["detail"]["state"], "unavailable");
    assert!(
        stop["remediation"]
            .as_str()
            .expect("remediation")
            .contains(&format!("migrate --db '{}'", db.display()))
    );
}

#[test]
fn installation_checks_fail_closed_on_a_record_without_usable_paths() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let mut store = Database::open(&db).expect("open");
    for (step, detail) in [
        ("owner_authentication", serde_json::json!({})),
        ("vault", serde_json::json!({"file": "relative"})),
        (
            "projects",
            serde_json::json!({"provider": {"route_file": 1}}),
        ),
    ] {
        store.complete_setup_step(step, &detail, NOW).expect("step");
    }
    drop(store);
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    for id in &INSTALLATION_IDS[..4] {
        let check = check_by_id(&report, id);
        assert_eq!(check["severity"], "fail", "{id}");
        assert_eq!(check["detail"]["reason"], "record_invalid", "{id}");
    }
}

const SKILL_FIXTURE: &str = include_str!("../../../fixtures/extensions/skill_alpha.json");
const MCP_FIXTURE: &str = include_str!("../../../fixtures/extensions/mcp_alpha.json");
const WORKER_FIXTURE: &str = include_str!("../../../fixtures/extensions/tool_alpha_worker.json");
const LOCK_FIXTURE: &str = include_str!("../../../fixtures/extensions/lockfile_alpha.json");

fn install_fixture(db: &Path, snapshot_text: &str) -> i64 {
    let snapshot = impkeeper_orchestrator::parse_package_snapshot(snapshot_text).expect("snapshot");
    let mut store = Database::open(db).expect("open");
    store
        .install_extension_package(
            &ExtensionInstallRequest {
                target: InstallTarget::Project("project-a"),
                snapshot: &snapshot,
                actor: "owner",
            },
            &FixedClock::new(NOW),
            &Redactor::empty(),
        )
        .expect("install");
    Connection::open(db)
        .expect("open")
        .query_row(
            "SELECT install_seq FROM extension_installs WHERE extension_id = ?1 AND version = ?2",
            params![snapshot.manifest.id, snapshot.manifest.version.to_string()],
            |row| row.get(0),
        )
        .expect("install row")
}

#[test]
fn missing_database_fails_new_record_checks_and_skips_asset_check() {
    // Covered by `missing_database_fails_read_only_and_is_not_created`: the
    // three record checks fail closed with the missing-database reason and the
    // asset check is an info skip without `--ui-dir`.
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = dir.path().join("absent.sqlite");
    let out = run_doctor(&db, &["--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    for id in [
        "doctor.extension_integrity",
        "doctor.fts5",
        "doctor.workers_mcp",
    ] {
        let check = check_by_id(&report, id);
        assert_eq!(check["severity"], "fail", "{id}");
        assert_eq!(check["detail"]["reason"], "missing", "{id}");
        assert!(
            check["remediation"]
                .as_str()
                .expect("remediation")
                .contains("impkeeper migrate --db"),
            "{id}"
        );
    }
    let asset = check_by_id(&report, "doctor.asset_compatibility");
    assert_eq!(asset["severity"], "info");
    assert_eq!(asset["detail"]["assets_checked"], 0);
    assert!(asset["detail"]["ui_dir"].is_null());
}

#[test]
fn extension_integrity_check_verifies_records_and_fails_closed_on_tampering() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let skill = impkeeper_orchestrator::parse_package_snapshot(SKILL_FIXTURE).expect("skill");
    let mut store = Database::open(&db).expect("open");
    store
        .install_extension_package(
            &ExtensionInstallRequest {
                target: InstallTarget::Project("project-a"),
                snapshot: &skill,
                actor: "owner",
            },
            &FixedClock::new(NOW),
            &Redactor::empty(),
        )
        .expect("install");
    store
        .cache_extension_package(&skill, "owner", &FixedClock::new(NOW), &Redactor::empty())
        .expect("cache");
    drop(store);
    let lockfile = impkeeper_orchestrator::parse_lockfile(LOCK_FIXTURE).expect("lockfile");
    Connection::open(&db)
        .expect("open")
        .execute(
            "INSERT INTO extension_lock_revisions
                (project_id, revision, lock_json, revision_digest, written_by, created_at)
             VALUES (?1, 1, ?2, ?3, 'owner', ?4)",
            params![
                "project-a",
                lockfile.canonical_json(),
                lockfile.revision_digest(),
                NOW
            ],
        )
        .expect("lock revision");

    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0), "{report}");
    let check = check_by_id(&report, "doctor.extension_integrity");
    assert_eq!(check["severity"], "ok", "{check}");
    assert_eq!(check["detail"]["installs"], 1);
    assert_eq!(check["detail"]["cache_entries"], 1);
    assert_eq!(check["detail"]["lock_revisions"], 1);
    assert_eq!(check["detail"]["issue_count"], 0);
    assert_eq!(check["detail"]["issues"], serde_json::json!([]));
    assert!(check.get("remediation").is_none());

    let sql = |statement: &str| {
        Connection::open(&db)
            .expect("open")
            .execute_batch(statement)
            .expect("sql");
    };

    // A missing inventory file breaks the count and the declared entry point.
    sql("DELETE FROM extension_files WHERE path = 'scripts/run.sh'");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    assert_finding(
        &report,
        "doctor.extension_integrity",
        "fail",
        "file_count_mismatch",
    );
    assert_finding(
        &report,
        "doctor.extension_integrity",
        "fail",
        "entry_point_missing",
    );
    let check = check_by_id(&report, "doctor.extension_integrity");
    assert!(
        check["detail"]["subjects"]
            .as_array()
            .expect("subjects")
            .contains(&serde_json::json!("alpha-review@1.0.0"))
    );
    assert!(
        check["remediation"]
            .as_str()
            .expect("remediation")
            .contains("backup")
    );

    // A tampered stored cache rendition no longer matches its digest.
    sql("UPDATE extension_cache_entries SET instruction_body = 'tampered body'");
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(
        &report,
        "doctor.extension_integrity",
        "fail",
        "cache_rendition_mismatch",
    );

    // A tampered lock revision digest no longer matches its canonical lockfile.
    sql("DROP TRIGGER extension_lock_revisions_no_update;
         UPDATE extension_lock_revisions
         SET revision_digest = '0000000000000000000000000000000000000000000000000000000000000000'");
    let (_, report) = inspect(dir.path(), &db);
    assert_finding(
        &report,
        "doctor.extension_integrity",
        "fail",
        "lock_revision_mismatch",
    );
}

#[test]
fn extension_and_worker_checks_report_old_schema_and_missing_tables() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    Connection::open(&db)
        .expect("open")
        .execute_batch("DELETE FROM schema_migrations WHERE version >= 26")
        .expect("old schema");
    let (code, report) = inspect(dir.path(), &db);
    // The recorded schema now misses migrations 26+, so the schema check fails;
    // the new checks report their own old-schema states.
    assert_eq!(code, Some(1), "{report}");
    let extension = check_by_id(&report, "doctor.extension_integrity");
    assert_eq!(extension["severity"], "info");
    assert_eq!(extension["detail"]["state"], "not_recorded");
    let workers = check_by_id(&report, "doctor.workers_mcp");
    assert_eq!(workers["severity"], "info");
    assert_eq!(workers["detail"]["state"], "not_recorded");
    let fts = check_by_id(&report, "doctor.fts5");
    assert_eq!(fts["severity"], "ok");
    assert_eq!(fts["detail"]["knowledge_schema"], "not_current");

    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    Connection::open(&db)
        .expect("open")
        .execute_batch("DROP TABLE extension_installs; DROP TABLE extension_worker_runs;")
        .expect("drop");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    let extension = check_by_id(&report, "doctor.extension_integrity");
    assert_eq!(extension["severity"], "fail");
    assert_eq!(extension["detail"]["reason"], "table_missing");
    assert_eq!(
        extension["detail"]["missing_tables"],
        serde_json::json!(["extension_installs"])
    );
    // `impkeeper migrate` skips recorded migrations, so it is not offered.
    let remediation = extension["remediation"].as_str().expect("remediation");
    assert!(remediation.contains("restore the installation database from backup"));
    assert!(!remediation.contains("impkeeper migrate"));
    let workers = check_by_id(&report, "doctor.workers_mcp");
    assert_eq!(workers["severity"], "fail");
    assert_eq!(workers["detail"]["reason"], "table_missing");
    assert_eq!(
        workers["detail"]["missing_tables"],
        serde_json::json!(["extension_worker_runs"])
    );
    let remediation = workers["remediation"].as_str().expect("remediation");
    assert!(remediation.contains("restore the installation database from backup"));
    assert!(!remediation.contains("impkeeper migrate"));
}

#[test]
fn extension_integrity_check_handles_a_schema_26_database_without_cache_tables() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    // A database recorded at schema 26 has the extension registry but not the
    // migration-27 cache and lockfile tables.
    Connection::open(&db)
        .expect("open")
        .execute_batch(
            "DELETE FROM schema_migrations WHERE version >= 27;
             DROP TABLE extension_cache_files;
             DROP TABLE extension_cache_entries;
             DROP TABLE extension_lock_revisions;",
        )
        .expect("schema 26");
    let (_, report) = inspect(dir.path(), &db);
    let extension = check_by_id(&report, "doctor.extension_integrity");
    assert_eq!(extension["severity"], "ok", "{extension}");
    assert_eq!(extension["detail"]["installs"], 0);
    assert_eq!(extension["detail"]["cache_entries"], 0);
    assert_eq!(extension["detail"]["lock_revisions"], 0);
    assert_eq!(extension["detail"]["issue_count"], 0);
    let workers = check_by_id(&report, "doctor.workers_mcp");
    assert_eq!(workers["severity"], "info");
    assert_eq!(workers["detail"]["state"], "not_recorded");
}

#[test]
fn fts5_check_reports_ok_and_fails_closed_on_index_problems() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let sql = |statement: &str| {
        Connection::open(&db)
            .expect("open")
            .execute_batch(statement)
            .expect("sql");
    };

    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0), "{report}");
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "ok");
    assert_eq!(check["detail"]["events"], 0);
    assert_eq!(check["detail"]["indexed_events"], 0);
    assert_eq!(check["detail"]["knowledge_schema"], "exact");

    // An event without an index row is a row-count mismatch.
    sql("INSERT INTO events (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
         VALUES ('project-a', 'task-a', 'user_message', '{}', 1, 1, 1)");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "row_mismatch");
    assert_eq!(check["detail"]["events"], 1);
    assert_eq!(check["detail"]["indexed_events"], 0);

    // Adding the matching index row restores parity.
    sql(
        "INSERT INTO events_fts (rowid, project_id, task_id, event_type, text)
         VALUES (1, 'project-a', 'task-a', 'user_message', '{}')",
    );
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0), "{report}");
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "ok");
    assert_eq!(check["detail"]["events"], 1);
    assert_eq!(check["detail"]["indexed_events"], 1);

    // An index row with a different rowid fails even when the counts match:
    // `events_fts.rowid` is `events.seq`.
    sql("DELETE FROM events_fts WHERE rowid = 1;
         INSERT INTO events_fts (rowid, project_id, task_id, event_type, text)
         VALUES (2, 'project-a', 'task-a', 'user_message', '{}')");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "row_mismatch");
    assert_eq!(check["detail"]["events"], 1);
    assert_eq!(check["detail"]["indexed_events"], 1);
    assert_eq!(check["detail"]["missing_index_rows"], 1);
    assert_eq!(check["detail"]["extra_index_rows"], 1);

    // A missing FTS5 shadow table breaks the index.
    sql("DROP TABLE events_fts_data");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "shadow_tables_missing");
    assert_eq!(
        check["detail"]["missing_tables"],
        serde_json::json!(["events_fts_data"])
    );

    // A plain table with the same name is not the FTS5 index.
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let sql = |statement: &str| {
        Connection::open(&db)
            .expect("open")
            .execute_batch(statement)
            .expect("sql");
    };
    sql("DROP TABLE events_fts; CREATE TABLE events_fts (project_id TEXT)");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "not_fts5");

    sql("DROP TABLE events_fts");
    let (_, report) = inspect(dir.path(), &db);
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "table_missing");
    // Migration 1 is recorded, so `impkeeper migrate` would skip it.
    let remediation = check["remediation"].as_str().expect("remediation");
    assert!(remediation.contains("restore the installation database from backup"));
    assert!(!remediation.contains("impkeeper migrate"));

    // A drifted knowledge schema is refused by the read-only guard.
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    Connection::open(&db)
        .expect("open")
        .execute_batch("DROP TABLE knowledge_records")
        .expect("drift");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "knowledge_schema");
    assert!(
        check["remediation"]
            .as_str()
            .expect("remediation")
            .contains("restore the installation database from backup")
    );

    // All 13 knowledge tables are created unconditionally by migrations 21-25;
    // none present at schema 50 or later is a tampered database the runtime
    // knowledge schema guard refuses, not an ok state.
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    Connection::open(&db)
        .expect("open")
        .execute_batch(
            "DROP TABLE knowledge_records;
             DROP TABLE project_index_entries;
             DROP TABLE project_index_state;
             DROP TABLE knowledge_exclusions;
             DROP TABLE knowledge_deletion_log;
             DROP TABLE knowledge_preferences;
             DROP TABLE knowledge_promotion_requests;
             DROP TABLE knowledge_review_requests;
             DROP TABLE knowledge_retention_policies;
             DROP TABLE knowledge_boundary_settings;
             DROP TABLE knowledge_export_audit;
             DROP TABLE knowledge_index_telemetry;
             DROP TABLE knowledge_retrieval_telemetry;",
        )
        .expect("drop knowledge schema");
    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1), "{report}");
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "knowledge_schema");
    assert_eq!(
        check["message"], "the knowledge schema tables are absent",
        "{check}"
    );
    let remediation = check["remediation"].as_str().expect("remediation");
    assert!(remediation.contains("restore the installation database from backup"));
    assert!(!remediation.contains("impkeeper migrate"));
}

#[test]
fn fts5_check_offers_migrate_only_for_an_unmigrated_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = dir.path().join("empty.sqlite");
    Connection::open(&db).expect("create empty sqlite database");
    let (_, report) = inspect(dir.path(), &db);
    let check = check_by_id(&report, "doctor.fts5");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "table_missing");
    let remediation = check["remediation"].as_str().expect("remediation");
    assert!(remediation.contains("restore the installation database from backup"));
    assert!(remediation.contains("impkeeper migrate --db"));
}

#[test]
fn workers_mcp_check_verifies_records_and_fails_closed_on_broken_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let worker_seq = install_fixture(&db, WORKER_FIXTURE);
    let mcp_seq = install_fixture(&db, MCP_FIXTURE);
    let conn = Connection::open(&db).expect("open");
    let mcp_permission: String = conn
        .query_row(
            "SELECT permission_digest FROM extension_installs WHERE install_seq = ?1",
            params![mcp_seq],
            |row| row.get(0),
        )
        .expect("mcp permission digest");
    conn.execute(
        "INSERT INTO extension_worker_runs
            (project_id, install_seq, install_scope, extension_id, version, scope_kind, scope_id,
             entry_point_kind, entry_point_path, input_names_json, input_digest,
             env_names_json, credential_names_json, config_keys_json, timeout_seconds,
             outcome, reason, worker_started, worker_stopped, output_digest, output_size,
             actor, created_at)
         VALUES ('project-a', ?1, 'project', 'alpha-runner', '0.1.0', 'project', 'project-a',
             'executable', 'bin/run', '[]', ?2, '[]', '[]', '[]', 10,
             'ok', 'ok', 1, 1, '', 0, 'owner', ?3)",
        params![worker_seq, "a".repeat(64), NOW],
    )
    .expect("worker run");
    conn.execute(
        "INSERT INTO extension_mcp_servers
            (project_id, install_seq, install_scope, extension_id, version, server_id,
             transport_kind, transport_ref, timeout_seconds, permission_digest, state,
             approval_ref, registered_by, created_at, updated_at)
         VALUES ('project-a', ?1, 'project', 'alpha-mcp', '0.1.0', 'alpha-mcp',
             'stdio', 'fixture-mcp', 10, ?2, 'registered', 'approval-1', 'owner', ?3, ?3)",
        params![mcp_seq, mcp_permission, NOW],
    )
    .expect("mcp server");
    drop(conn);

    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(0), "{report}");
    let check = check_by_id(&report, "doctor.workers_mcp");
    assert_eq!(check["severity"], "ok", "{check}");
    assert_eq!(check["detail"]["worker_runs"], 1);
    assert_eq!(check["detail"]["mcp_servers"], 1);
    assert_eq!(check["detail"]["registered_servers"], 1);
    assert_eq!(check["detail"]["issue_count"], 0);

    let conn = Connection::open(&db).expect("open");
    // Tampered installations can hold rows the schema would refuse; disable
    // enforcement only on this fixture connection to plant them.
    conn.execute_batch("PRAGMA foreign_keys = OFF;")
        .expect("foreign keys off");
    // A worker run whose recorded entry point is not the manifest's worker entry.
    conn.execute(
        "INSERT INTO extension_worker_runs
            (project_id, install_seq, install_scope, extension_id, version, scope_kind, scope_id,
             entry_point_kind, entry_point_path, input_names_json, input_digest,
             env_names_json, credential_names_json, config_keys_json, timeout_seconds,
             outcome, reason, worker_started, worker_stopped, output_digest, output_size,
             actor, created_at)
         VALUES ('project-a', ?1, 'project', 'alpha-runner', '0.1.0', 'project', 'project-a',
             'script', 'bin/other', '[]', ?2, '[]', '[]', '[]', 10,
             'ok', 'ok', 0, 0, '', 0, 'owner', ?3)",
        params![worker_seq, "b".repeat(64), NOW],
    )
    .expect("broken worker run");
    // A registered MCP server whose permission digest and transport no longer
    // match the reviewed install and manifest.
    conn.execute(
        "UPDATE extension_mcp_servers
         SET permission_digest = '0000000000000000000000000000000000000000000000000000000000000000',
             transport_ref = 'not a host token'
         WHERE server_id = 'alpha-mcp'",
        [],
    )
    .expect("tamper mcp server");
    // History rows cannot exist without their server row.
    conn.execute(
        "INSERT INTO extension_mcp_health_checks
            (server_seq, project_id, server_id, outcome, reason, connected, tools_count, checked_by, created_at)
         VALUES (9999, 'project-a', 'ghost-mcp', 'ok', 'ok', 1, 0, 'owner', ?1)",
        params![NOW],
    )
    .expect("orphan health");
    conn.execute(
        "INSERT INTO extension_mcp_calls
            (server_seq, project_id, server_id, tool_name, arguments_digest, outcome, reason,
             is_error, output_digest, output_size, called_by, created_at)
         VALUES (9999, 'project-a', 'ghost-mcp', 'lookup', ?1, 'ok', 'ok', 0, '', 0, 'owner', ?2)",
        params!["c".repeat(64), NOW],
    )
    .expect("orphan call");
    drop(conn);

    let (code, report) = inspect(dir.path(), &db);
    assert_eq!(code, Some(1));
    for label in [
        "worker_entry_mismatch",
        "worker_entry_missing",
        "mcp_permission_mismatch",
        "mcp_transport_invalid",
        "mcp_health_orphaned",
        "mcp_call_orphaned",
    ] {
        assert_finding(&report, "doctor.workers_mcp", "fail", label);
    }
    let check = check_by_id(&report, "doctor.workers_mcp");
    assert!(
        check["detail"]["subjects"]
            .as_array()
            .expect("subjects")
            .contains(&serde_json::json!("alpha-runner@0.1.0"))
    );
    assert!(
        check["remediation"]
            .as_str()
            .expect("remediation")
            .contains("extension_worker_")
    );
}

fn web_bundle(dir: &Path) {
    fs::write(
        dir.join("index.html"),
        "<!doctype html><html><head><link rel=\"stylesheet\" href=\"./assets/app-1.css\"><script type=\"module\" crossorigin src=\"/assets/app-1.js\"></script><link rel=\"preload\" href=\"https://cdn.example.com/x.js\"></head><body><a href=\"#section\">x</a></body></html>",
    )
    .expect("index");
    fs::create_dir(dir.join("assets")).expect("assets");
    fs::write(
        dir.join("assets/app-1.js"),
        "console.log('ASSET-CANARY-8f2a');",
    )
    .expect("js");
    fs::write(dir.join("assets/app-1.css"), "body{}").expect("css");
}

#[test]
fn asset_compatibility_check_validates_a_bundle_read_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    set_mode(dir.path(), 0o700);
    let db = migrated_db(dir.path());
    let bundle = tempfile::tempdir().expect("bundle");
    web_bundle(bundle.path());
    let before = snapshot(bundle.path());

    let out = doctor_cmd()
        .args(["doctor", "--db"])
        .arg(&db)
        .args(["--json", "--ui-dir"])
        .arg(bundle.path())
        .output()
        .expect("run doctor");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(snapshot(bundle.path()), before);
    let report = report_of(&out);
    let check = check_by_id(&report, "doctor.asset_compatibility");
    assert_eq!(check["severity"], "ok", "{check}");
    assert_eq!(check["detail"]["assets_checked"], 2);
    assert_eq!(
        check["detail"]["ui_dir"],
        bundle.path().display().to_string()
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("ASSET-CANARY-8f2a"), "asset content echoed");

    // A referenced asset that is absent fails with its path.
    fs::remove_file(bundle.path().join("assets/app-1.css")).expect("remove css");
    let out = doctor_cmd()
        .args(["doctor", "--db"])
        .arg(&db)
        .args(["--json", "--ui-dir"])
        .arg(bundle.path())
        .output()
        .expect("run doctor");
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let check = check_by_id(&report, "doctor.asset_compatibility");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "asset_missing");
    assert_eq!(
        check["detail"]["missing"],
        serde_json::json!(["/assets/app-1.css"])
    );
    assert!(
        check["remediation"]
            .as_str()
            .expect("remediation")
            .contains("cd ui && npm run build")
    );

    // Human output agrees with the JSON report.
    let human = doctor_cmd()
        .args(["doctor", "--db"])
        .arg(&db)
        .arg("--ui-dir")
        .arg(bundle.path())
        .output()
        .expect("run doctor");
    assert_eq!(human.status.code(), Some(1));
    let human_text = String::from_utf8_lossy(&human.stdout);
    assert!(human_text.contains(
        "fail doctor.asset_compatibility the web UI bundle is missing 1 asset(s) referenced by index.html"
    ));
    assert!(
        human_text
            .contains("     remediation: rebuild the web UI bundle (`cd ui && npm run build`)")
    );

    // A bundle the serve loader refuses fails closed, also under --strict.
    std::os::unix::fs::symlink(
        bundle.path().join("assets/app-1.js"),
        bundle.path().join("assets/link.js"),
    )
    .expect("symlink");
    let out = doctor_cmd()
        .args(["doctor", "--db"])
        .arg(&db)
        .args(["--json", "--strict", "--ui-dir"])
        .arg(bundle.path())
        .output()
        .expect("run doctor");
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let check = check_by_id(&report, "doctor.asset_compatibility");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "bundle_invalid");

    // A missing bundle directory fails with its own reason.
    let missing = bundle.path().join("absent");
    let out = doctor_cmd()
        .args(["doctor", "--db"])
        .arg(&db)
        .args(["--json", "--ui-dir"])
        .arg(&missing)
        .output()
        .expect("run doctor");
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    let check = check_by_id(&report, "doctor.asset_compatibility");
    assert_eq!(check["severity"], "fail");
    assert_eq!(check["detail"]["reason"], "ui_dir_missing");
    assert!(
        check["detail"]["ui_dir"]
            .as_str()
            .expect("ui_dir")
            .ends_with("absent")
    );

    // The reference scan is a text heuristic with an attribute boundary:
    // attribute names that merely end in the searched name (`data-href`,
    // `xlink:href`) are not asset references.
    let heuristic = tempfile::tempdir().expect("bundle");
    fs::write(
        heuristic.path().join("index.html"),
        "<!doctype html><img data-href=\"./assets/absent.png\" xlink:href=\"./assets/absent.svg\"><script src=\"./assets/app.js\"></script>",
    )
    .expect("index");
    fs::create_dir(heuristic.path().join("assets")).expect("assets");
    fs::write(heuristic.path().join("assets/app.js"), "x").expect("js");
    let out = doctor_cmd()
        .args(["doctor", "--db"])
        .arg(&db)
        .args(["--json", "--ui-dir"])
        .arg(heuristic.path())
        .output()
        .expect("run doctor");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report = report_of(&out);
    let check = check_by_id(&report, "doctor.asset_compatibility");
    assert_eq!(check["severity"], "ok", "{check}");
    assert_eq!(check["detail"]["assets_checked"], 1);
}
