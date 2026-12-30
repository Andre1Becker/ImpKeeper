use std::process::{Command, Output};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::{EventType, NewEvent};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_storage::{Database, ReplayOutcome, Transition};
use serde_json::Value;

const NOW: i64 = 1_767_225_600;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_impkeeper"))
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
    assert_eq!(value["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    let applied = value["applied"].as_array().expect("applied");
    assert_eq!(applied.len(), impkeeper_storage::MIGRATIONS.len());
    assert_eq!(
        applied.last().expect("latest migration")["name"],
        "0051_telemetry_retention_schedule"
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
    let cursor = impkeeper_core::cursor::encode_cursor(&secret, "project-a", "task-1", first.seq)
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
        .env_remove("IMPKEEPER_ALLOW_LIVE_CALLS")
        .env_remove("IMPKEEPER_LIVE_ROUTES")
        .env_remove("IMPKEEPER_COST_CEILING_EUR")
        .output()
        .expect("run guard");
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("live calls disabled"));

    // Explicitly enabling live calls without route rules still fails closed.
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env_remove("IMPKEEPER_LIVE_ROUTES")
        .output()
        .expect("run guard");
    assert!(out.status.success(), "missing rules must stay denied");
    assert!(String::from_utf8_lossy(&out.stdout).contains("live_route_missing"));

    // The legacy EUR ceiling variable authorizes nothing (Q269).
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_COST_CEILING_EUR", "5")
        .env_remove("IMPKEEPER_LIVE_ROUTES")
        .output()
        .expect("run guard");
    assert!(
        out.status.success(),
        "legacy EUR ceiling must not authorize live calls"
    );

    // Invalid route rules fail closed and authorize nothing.
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env(
            "IMPKEEPER_LIVE_ROUTES",
            "[{\"provider\":\"x\",\"account_id\":\"y\",\"mode\":\"api_key\"}]",
        )
        .output()
        .expect("run guard");
    assert!(out.status.success(), "invalid rules must stay denied");
    assert!(String::from_utf8_lossy(&out.stdout).contains("live_route_invalid"));

    // Valid routes without the opt-in flag authorize nothing.
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env_remove("IMPKEEPER_ALLOW_LIVE_CALLS")
        .env("IMPKEEPER_LIVE_ROUTES", routes)
        .output()
        .expect("run guard");
    assert!(out.status.success(), "opt-in flag is required");
    assert!(String::from_utf8_lossy(&out.stdout).contains("live_not_allowed"));

    // A fully authorized environment is rejected by the default-CI guard.
    let out = cli()
        .arg("assert-live-calls-disabled")
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", routes)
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
fn subscription_fixture_roundtrip_and_reset_guard() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fixture_dir = dir.path().join("wp03-subscription");
    let out = run(&[
        "subscription-fixture",
        "--dir",
        fixture_dir.to_str().unwrap(),
    ]);
    let value = json_stdout(&out);
    assert_eq!(value["ok"], true);
    assert_eq!(value["canary_absent"], true);
    assert_eq!(value["routes"], 4);
    assert_eq!(value["subscription_runs"], 2);
    assert_eq!(value["ledger_version"], 1);
    assert!(value["checks"].as_u64().expect("checks") >= 40);
    let ledger =
        std::fs::read_to_string(fixture_dir.join("live-smoke-ledger.json")).expect("ledger file");
    assert!(ledger.contains("2026-01-01"));
    assert!(!ledger.contains("CANARY_SUBSCRIPTION_FIXTURE_WP03_5B9C"));
    let store = std::fs::read_to_string(fixture_dir.join("subscription-tokens.json"))
        .expect("token store file");
    assert!(store.contains("openai/openai-sub"));
    assert!(store.contains("anthropic/anthropic-sub"));
    assert!(store.contains("gemini/gemini-sub"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(fixture_dir.join("subscription-tokens.json"))
            .expect("meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    // An existing token store is not overwritten without --reset.
    let again = cli()
        .args([
            "subscription-fixture",
            "--dir",
            fixture_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run fixture again");
    assert!(!again.status.success());
    let reset = run(&[
        "subscription-fixture",
        "--dir",
        fixture_dir.to_str().unwrap(),
        "--reset",
    ]);
    let value = json_stdout(&reset);
    assert_eq!(value["ok"], true);
}

#[test]
fn subscription_client_id_resolves_defaults_and_local_config_without_secret() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    let profile_dir = home
        .join(".hermes")
        .join("profiles")
        .join("impkeeper")
        .join("live-smoke");
    std::fs::create_dir_all(&profile_dir).expect("profile dir");

    let isolated = |args: &[&str]| {
        cli()
            .args(args)
            .env("HOME", &home)
            .env_remove("IMPKEEPER_SUBSCRIPTION_CLIENT_ID")
            .env_remove("IMPKEEPER_OAUTH_CLIENT_CONFIG")
            .env_remove("IMPKEEPER_OAUTH_DISCOVERY_ROOTS")
            .output()
            .expect("run cli")
    };

    // Without any local configuration the Gemini route fails closed: no Google
    // client configuration is embedded in the repository.
    let unconfigured = isolated(&["subscription-client-id", "--provider", "gemini"]);
    assert!(!unconfigured.status.success());
    assert!(
        String::from_utf8_lossy(&unconfigured.stderr)
            .contains("subscription_client_id_unavailable"),
        "{}",
        String::from_utf8_lossy(&unconfigured.stderr)
    );

    let out = isolated(&["subscription-client-id", "--provider", "openai"]);
    let value = json_stdout(&out);
    assert_eq!(value["ok"], true);
    assert_eq!(value["provider"], "openai");
    assert_eq!(value["route_class"], "experimental");
    assert_eq!(value["client_id"], "app_EMoamEEZ73f0CkXaXp7hrann");
    assert_eq!(value["client_secret_present"], false);
    assert_eq!(value["client_id_source"], "builtin");

    let out = isolated(&["subscription-client-id", "--provider", "anthropic"]);
    let value = json_stdout(&out);
    assert_eq!(value["client_id"], "9d1c250a-e61b-44d9-88ed-5944d1962f5e");
    assert_eq!(value["client_secret_present"], false);
    assert_eq!(value["client_id_source"], "builtin");

    // A local client config file in the Hermes profile directory (mode 0600,
    // outside the repository) resolves the Gemini route and keeps the secret
    // out of the output.
    let google_id = format!(
        "{}{}{}",
        "1071006060591-", "fixtureconfig1234567890", ".apps.googleusercontent.com"
    );
    let google_secret = format!("{}{}", "GOCS", "PX-fixture-config-secret-0123456789");
    let config_path = profile_dir.join("oauth-clients.json");
    std::fs::write(
        &config_path,
        format!(
            "{{\"version\":1,\"clients\":{{\"gemini\":{{\"client_id\":\"{google_id}\",\"client_secret\":\"{google_secret}\"}}}}}}"
        ),
    )
    .expect("write config");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(0o600))
            .expect("chmod");
    }
    let out = isolated(&["subscription-client-id", "--provider", "gemini"]);
    let value = json_stdout(&out);
    assert_eq!(value["ok"], true);
    assert_eq!(value["provider"], "gemini");
    assert_eq!(value["client_id"], google_id);
    assert_eq!(value["client_secret_present"], true);
    assert_eq!(
        value["client_id_source"],
        format!("local-config:{}", config_path.display())
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains(&google_secret));

    // An explicitly empty override is refused instead of falling back.
    let refused = cli()
        .args(["subscription-client-id", "--provider", "gemini"])
        .env("HOME", &home)
        .env("IMPKEEPER_SUBSCRIPTION_CLIENT_ID", "")
        .output()
        .expect("run cli");
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("subscription_client_id_invalid"),
        "empty override refused: {}",
        String::from_utf8_lossy(&refused.stderr)
    );

    // An explicit override is reported as the env source (secret still from
    // the local config).
    let overridden = cli()
        .args(["subscription-client-id", "--provider", "gemini"])
        .env("HOME", &home)
        .env(
            "IMPKEEPER_SUBSCRIPTION_CLIENT_ID",
            "1071006060591-override.apps.googleusercontent.com",
        )
        .output()
        .expect("run cli");
    let value = json_stdout(&overridden);
    assert_eq!(
        value["client_id"],
        "1071006060591-override.apps.googleusercontent.com"
    );
    assert_eq!(value["client_secret_present"], true);
    assert_eq!(
        value["client_id_source"],
        "env:IMPKEEPER_SUBSCRIPTION_CLIENT_ID"
    );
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

#[test]
fn live_smoke_command_refuses_and_plans_without_live_call() {
    const CANARY: &str = "CANARY_LIVE_COMMAND_CLI_WP03_4D7E";
    const ROUTES: &str = r#"[{"provider":"deepseek","account_id":"deepseek-api","mode":"api_key","total":{"amount":10,"currency":"USD"},"per_run":{"amount":2,"currency":"USD"}},{"provider":"openai","account_id":"openai-sub","mode":"subscription"}]"#;
    let dir = tempfile::tempdir().expect("tempdir");
    let ledger = dir.path().join("live-smoke-ledger.json");
    let ledger_arg = ledger.to_str().expect("ledger path");

    let base_args = |provider: &str, account: &str, model: &str, plan_only: bool| -> Vec<String> {
        let mut args: Vec<String> = [
            "live-smoke",
            "--ledger",
            ledger_arg,
            "--provider",
            provider,
            "--account-id",
            account,
            "--model",
            model,
            "--credential-env",
            "IMPKEEPER_LIVE_SMOKE_TEST_KEY",
            "--input-price-per-million",
            "1",
            "--output-price-per-million",
            "2",
            "--price-currency",
            "USD",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        if plan_only {
            args.push("--plan-only".into());
        }
        args
    };

    // Default environment denies before any provider or ledger work.
    let out = cli()
        .args(base_args("deepseek", "deepseek-api", "deepseek-chat", true))
        .env_remove("IMPKEEPER_ALLOW_LIVE_CALLS")
        .env_remove("IMPKEEPER_LIVE_ROUTES")
        .env("IMPKEEPER_LIVE_SMOKE_TEST_KEY", CANARY)
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success(), "default environment must deny");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("live_not_allowed"), "stderr: {stderr}");
    assert!(!ledger.exists(), "denial must not write a ledger");
    assert!(!stderr.contains(CANARY));
    assert!(!String::from_utf8_lossy(&out.stdout).contains(CANARY));

    // Authorized API-key route: --plan-only validates and prints the plan.
    let out = cli()
        .args(base_args("deepseek", "deepseek-api", "deepseek-chat", true))
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .env("IMPKEEPER_LIVE_SMOKE_TEST_KEY", CANARY)
        .output()
        .expect("run live-smoke plan");
    let value = json_stdout(&out);
    assert_eq!(value["ok"], true);
    assert_eq!(value["plan_only"], true);
    assert_eq!(value["provider"], "deepseek");
    assert_eq!(value["route_mode"], "api_key");
    assert_eq!(value["total"]["amount"], 10.0);
    assert_eq!(value["per_run"]["amount"], 2.0);
    assert_eq!(value["abort_thresholds"]["total"]["amount"], 8.0);
    assert_eq!(value["abort_thresholds"]["per_run"]["amount"], 1.6);
    assert!(!ledger.exists(), "--plan-only must not write a ledger");
    assert!(!String::from_utf8_lossy(&out.stdout).contains(CANARY));

    // Unsupported provider adapter.
    let out = cli()
        .args(base_args("ollama_local", "local-1", "llama", true))
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .env("IMPKEEPER_LIVE_SMOKE_TEST_KEY", CANARY)
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("live_provider_unsupported"));

    // Missing credential environment variable.
    let out = cli()
        .args(base_args("deepseek", "deepseek-api", "deepseek-chat", true))
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .env_remove("IMPKEEPER_LIVE_SMOKE_TEST_KEY")
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("live_credential_invalid"));

    // Subscription routes require the explicit experimental opt-in, a token store and a token entry.
    let out = cli()
        .args(base_args("openai", "openai-sub", "gpt-5-codex", true))
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .env("IMPKEEPER_LIVE_SMOKE_TEST_KEY", CANARY)
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("live_experimental_opt_in_required"),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let store_path = dir.path().join("subscription-tokens.json");
    let store_arg = store_path.to_str().expect("store path");
    let subscription_plan_args = |store: &str| -> Vec<String> {
        [
            "live-smoke",
            "--ledger",
            ledger_arg,
            "--provider",
            "openai",
            "--account-id",
            "openai-sub",
            "--model",
            "gpt-5-codex",
            "--token-store",
            store,
            "--experimental-opt-in",
            "--plan-only",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    };
    let out = cli()
        .args(subscription_plan_args(store_arg))
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("subscription_auth_missing"),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    std::fs::write(
        &store_path,
        r#"{"version":1,"routes":{"openai/openai-sub":{"access_token":"opaque-access-token","refresh_token":null,"expires_at":null,"account_label":null,"experimental_opt_in":true,"recorded_at":1767225600}}}"#,
    )
    .expect("write store");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&store_path, std::fs::Permissions::from_mode(0o600))
            .expect("chmod store");
    }
    let out = cli()
        .args(subscription_plan_args(store_arg))
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .output()
        .expect("run live-smoke plan");
    let value = json_stdout(&out);
    assert_eq!(value["ok"], true);
    assert_eq!(value["plan_only"], true);
    assert_eq!(value["provider"], "openai");
    assert_eq!(value["route_mode"], "subscription");
    assert_eq!(value["route_class"], "experimental");
    assert_eq!(value["experimental"], true);
    assert_eq!(value["total"], Value::Null);
    assert_eq!(value["per_run"], Value::Null);
    assert_eq!(value["abort_thresholds"], Value::Null);
    assert!(!ledger.exists(), "--plan-only must not write a ledger");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("opaque-access-token"));

    // Missing, malformed and mismatched price snapshots.
    let out = cli()
        .args([
            "live-smoke",
            "--ledger",
            ledger_arg,
            "--provider",
            "deepseek",
            "--account-id",
            "deepseek-api",
            "--model",
            "deepseek-chat",
            "--credential-env",
            "IMPKEEPER_LIVE_SMOKE_TEST_KEY",
            "--plan-only",
        ])
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .env("IMPKEEPER_LIVE_SMOKE_TEST_KEY", CANARY)
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("live_pricing_missing"));

    let mut args = base_args("deepseek", "deepseek-api", "deepseek-chat", true);
    let currency_index = args
        .iter()
        .position(|arg| *arg == "USD")
        .expect("currency arg");
    args[currency_index] = "usd".into();
    let out = cli()
        .args(&args)
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .env("IMPKEEPER_LIVE_SMOKE_TEST_KEY", CANARY)
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("live_pricing_invalid"));

    let mut args = base_args("deepseek", "deepseek-api", "deepseek-chat", true);
    let currency_index = args
        .iter()
        .position(|arg| *arg == "USD")
        .expect("currency arg");
    args[currency_index] = "EUR".into();
    let out = cli()
        .args(&args)
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .env("IMPKEEPER_LIVE_SMOKE_TEST_KEY", CANARY)
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("live_currency_mismatch"));

    // Invalid model id.
    let out = cli()
        .args(base_args("deepseek", "deepseek-api", "bad model", true))
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .env("IMPKEEPER_LIVE_SMOKE_TEST_KEY", CANARY)
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("live_model_invalid"));

    // A persisted ledger at the total abort threshold denies the next plan.
    std::fs::write(
        &ledger,
        r#"{"version":1,"routes":{"deepseek/deepseek-api":{"currency":"USD","total_spent":8.0,"cost_unknown":false,"over_limit":false,"subscription_run_dates":[]}},"records":[]}"#,
    )
    .expect("seed ledger");
    let out = cli()
        .args(base_args("deepseek", "deepseek-api", "deepseek-chat", true))
        .env("IMPKEEPER_ALLOW_LIVE_CALLS", "1")
        .env("IMPKEEPER_LIVE_ROUTES", ROUTES)
        .env("IMPKEEPER_LIVE_SMOKE_TEST_KEY", CANARY)
        .output()
        .expect("run live-smoke");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("live_total_abort_threshold"),
        "stderr: {stderr}"
    );
    assert!(!stderr.contains(CANARY));
    assert!(!String::from_utf8_lossy(&out.stdout).contains(CANARY));
}

#[test]
fn replay_view_prints_the_recorded_run_and_never_creates_a_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("view.sqlite");
    let db_arg = db_path.to_str().expect("path");
    let args = [
        "replay-view",
        "--db",
        db_arg,
        "--project",
        "project-a",
        "--task",
        "task",
    ];
    assert!(!run(&args).status.success());
    assert!(!db_path.exists());

    let clock = FixedClock::new(NOW);
    let mut db =
        Database::open_migrated(&db_path, &clock, &mut DeterministicRandom::new(3)).expect("open");
    db.create_task_with_goal("project-a", "task", "goal", &clock, &Redactor::empty())
        .expect("task");
    drop(db);

    let value = json_stdout(&run(&args));
    assert_eq!(value["view_version"], 1);
    assert_eq!(value["checkpoints"][0]["state"]["goal"], "goal");
    assert_eq!(value["effects"], serde_json::json!([]));
}

#[test]
fn fork_task_prints_the_origin_link() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fork.sqlite");
    let db_arg = db_path.to_str().expect("path");
    let clock = FixedClock::new(NOW);
    let mut db =
        Database::open_migrated(&db_path, &clock, &mut DeterministicRandom::new(3)).expect("open");
    db.create_task_with_goal("project-a", "origin", "goal", &clock, &Redactor::empty())
        .expect("task");
    drop(db);

    let out = run(&[
        "fork-task",
        "--db",
        db_arg,
        "--project",
        "project-a",
        "--origin",
        "origin",
        "--checkpoint",
        "1",
        "--task",
        "fork-1",
        "--worktree",
        "worktrees/fork-1",
    ]);
    let value = json_stdout(&out);
    assert_eq!(value["origin_task_id"], "origin");
    assert_eq!(value["task_id"], "fork-1");
}
