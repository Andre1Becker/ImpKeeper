use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use impkeeper_core::clock::FixedClock;
use impkeeper_security::audit::{AuditAction, AuditInput, AuditLog};
use impkeeper_storage::Database;
use rusqlite::{Connection, params};
use serde_json::Value;

const NOW: i64 = 1_767_225_600;

const CHECK_IDS: [&str; 8] = [
    "doctor.binary_version",
    "doctor.data_directory",
    "doctor.schema_migrations",
    "doctor.sqlite_integrity",
    "doctor.audit_chain",
    "doctor.live_call_guard",
    "doctor.canary_scan",
    "doctor.setup",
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
fn doctor_reports_healthy_installation_human_and_json_and_stays_read_only() {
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
    assert_eq!(report["summary"]["ok"], 6);
    assert_eq!(report["summary"]["info"], 2);
    assert_eq!(report["summary"]["warn"], 0);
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
            "{\"contract_version\":1,\"strict\":false,\"passed\":true,\"summary\":{\"ok\":6,\"info\":2,\"warn\":0,\"fail\":0},\"checks\":[{\"id\":\"doctor.binary_version\",\"severity\":\"ok\",\"message\":"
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
        6
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.starts_with("info doctor.canary_scan "))
            .count(),
        1
    );
    assert!(human.contains("audit hash chain verified (2 entries)"));
    assert!(human.contains("summary: ok=6 info=2 warn=0 fail=0 strict=false passed"));
    assert!(!human.contains("ok   doctor"), "human lines are not padded");
    assert!(!human.trim_start().starts_with('{'));

    // --strict without warnings still passes.
    let out = run_doctor(&db, &["--strict"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("strict=true passed"));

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
    assert_eq!(report["summary"]["fail"], 4);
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
    assert_eq!(pending[0]["name"], "0048_autonomy_overrides");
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
    assert_eq!(report["summary"]["warn"], 1);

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
    assert_eq!(check["severity"], "info");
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
    assert_eq!(setup(&["--json"]).1["severity"], "warn");
    impkeeper_storage::db::Database::open(&db)
        .expect("open")
        .activate_setup(NOW)
        .expect("activate");
    let (code, check) = setup(&["--json", "--strict"]);
    assert_eq!(code, Some(0));
    assert_eq!(check["severity"], "ok");

    rusqlite::Connection::open(&db)
        .expect("open")
        .execute_batch("DROP TABLE setup_steps")
        .expect("drop");
    let (code, check) = setup(&["--json"]);
    assert_eq!(code, Some(1));
    assert_eq!(check["severity"], "fail");
}
