//! Effective autonomy and persistent overrides (ADR 0193). Fixtures only.

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_storage::Database;
use impkeeper_storage::autonomy::{AutonomyScope, EffectiveAutonomy};
use impkeeper_storage::registry::{AgentProfileDraft, ProjectDraft};

use AutonomyScope::{Profile, Project};

fn effective(db: &Database, id: &str) -> (&'static str, &'static str) {
    let EffectiveAutonomy { level, source } = db.effective_autonomy(id).expect("effective");
    (level, source)
}

#[test]
fn overrides_resolve_narrowest_first_and_refuse_bad_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("db");
    let mut db = Database::open_migrated(
        &path,
        &FixedClock::new(100),
        &mut DeterministicRandom::new(7),
    )
    .expect("open");
    db.create_agent_profile(
        &AgentProfileDraft {
            name: "Helper".into(),
            slug: Some("Helper".into()),
            instructions: None,
            preferred_model: None,
            autonomy_level: Some("assistant".into()),
        },
        100,
    )
    .expect("profile");
    db.create_project(
        &ProjectDraft {
            name: "App".into(),
            slug: Some("App".into()),
            root: dir.path().join("app").to_string_lossy().into_owned(),
            policy_preset: "standard".into(),
            agent_profile: "helper".into(),
            adopt: false,
            indexing: None,
        },
        100,
        &[],
    )
    .expect("project");

    assert_eq!(effective(&db, "other"), ("autonomous", "default"));
    assert_eq!(effective(&db, "app"), ("assistant", "profile"));
    db.set_autonomy_override(Profile, "helper", Some("operator"), None, 101)
        .expect("profile override");
    assert_eq!(effective(&db, "app"), ("operator", "profile_override"));
    db.set_autonomy_override(Project, "app", Some("observer"), None, 102)
        .expect("project override");
    assert_eq!(effective(&db, "APP"), ("observer", "project_override"));
    // The record keeps its creation level.
    assert_eq!(
        db.list_agent_profiles(1).expect("list")[0].autonomy_level,
        "assistant"
    );

    for (scope, slug, level, expected, label) in [
        (
            Project,
            "app",
            Some("custom"),
            Some("observer"),
            "invalid_autonomy_level",
        ),
        (
            Project,
            "app",
            Some("Observer"),
            Some("observer"),
            "invalid_autonomy_level",
        ),
        (Project, "app", Some("developer"), None, "autonomy_conflict"),
        (Project, "app", None, Some("operator"), "autonomy_conflict"),
        (Project, "other", Some("developer"), None, "unknown_project"),
        (
            Profile,
            "other",
            Some("developer"),
            None,
            "unknown_agent_profile",
        ),
    ] {
        let error = db
            .set_autonomy_override(scope, slug, level, expected, 103)
            .expect_err("refused");
        assert_eq!(error.label(), label);
    }
    assert_eq!(effective(&db, "app"), ("observer", "project_override"));

    // Overrides survive a reopen until they are cleared.
    drop(db);
    let mut db = Database::open(&path).expect("reopen");
    let stored = db.autonomy_override(Project, "APP").expect("stored");
    assert_eq!(
        (stored.slug.as_str(), stored.level),
        ("App", Some("observer"))
    );
    db.set_autonomy_override(Project, "app", None, Some("observer"), 104)
        .expect("clear");
    assert_eq!(effective(&db, "app"), ("operator", "profile_override"));
    db.set_autonomy_override(Profile, "helper", None, Some("operator"), 105)
        .expect("clear");
    assert_eq!(effective(&db, "app"), ("assistant", "profile"));

    let raw = rusqlite::Connection::open(&path).expect("raw");
    raw.execute_batch(
        "PRAGMA ignore_check_constraints = ON; PRAGMA foreign_keys = OFF;
         UPDATE agent_profiles SET autonomy_level = 'custom';",
    )
    .expect("corrupt");
    let error = db.effective_autonomy("app").expect_err("unknown level");
    assert_eq!(error.label(), "autonomy_unavailable");
    raw.execute_batch("DELETE FROM agent_profiles")
        .expect("orphan");
    let error = db.effective_autonomy("app").expect_err("no profile");
    assert_eq!(error.label(), "autonomy_unavailable");
}
