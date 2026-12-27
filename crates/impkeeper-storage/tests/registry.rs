//! Project and agent profile registry (WP18 slice 1).

use impkeeper_core::clock::SystemClock;
use impkeeper_core::ids::SystemRandom;
use impkeeper_storage::db::Database;
use impkeeper_storage::registry::{AgentProfileDraft, ProjectDraft, RegistryError};
use tempfile::tempdir;

fn database(dir: &std::path::Path) -> Database {
    Database::open_migrated(dir.join("state.db"), &SystemClock, &mut SystemRandom).expect("db")
}

fn profile(name: &str) -> AgentProfileDraft {
    AgentProfileDraft {
        name: name.into(),
        ..AgentProfileDraft::default()
    }
}

fn project(root: &std::path::Path) -> ProjectDraft {
    ProjectDraft {
        name: "My Web App".into(),
        slug: None,
        root: root.to_str().expect("utf8").into(),
        policy_preset: "standard".into(),
        agent_profile: "helper".into(),
    }
}

#[test]
fn unset_values_take_the_defaults() {
    let dir = tempdir().expect("dir");
    let mut db = database(dir.path());
    let created = db
        .create_agent_profile(&profile("Helper"), 7)
        .expect("profile");
    assert_eq!(created.slug, "helper");
    assert_eq!(created.instructions, "");
    assert_eq!(created.preferred_model, None);
    assert_eq!(created.autonomy_level, "autonomous");

    let root = dir.path().join("app");
    let created = db.create_project(&project(&root), 8).expect("project");
    assert_eq!(created.slug, "my-web-app");
    assert_eq!(created.data_class, "confidential");
    assert!(
        root.is_dir(),
        "a missing root becomes a new empty directory"
    );
    assert_eq!(db.list_projects(10).expect("list"), vec![created]);
    assert_eq!(db.list_agent_profiles(10).expect("list").len(), 1);
}

#[test]
fn one_profile_serves_several_projects_and_existing_roots_stay() {
    let dir = tempdir().expect("dir");
    let mut db = database(dir.path());
    db.create_agent_profile(&profile("Helper"), 1)
        .expect("profile");
    std::fs::write(dir.path().join("keep.txt"), "x").expect("file");
    db.create_project(&project(dir.path()), 2).expect("first");
    let mut second = project(dir.path());
    second.slug = Some("Existing_task-id".into());
    db.create_project(&second, 3).expect("second");
    assert_eq!(db.list_projects(10).expect("list").len(), 2);
    assert!(dir.path().join("keep.txt").is_file());
}

#[test]
fn refused_drafts_write_nothing() {
    let dir = tempdir().expect("dir");
    let mut db = database(dir.path());
    db.create_agent_profile(&profile("Helper"), 1)
        .expect("profile");
    let root = dir.path().join("new");
    let file = dir.path().join("file");
    std::fs::write(&file, "x").expect("file");

    type Change<'a> = &'a dyn Fn(&mut ProjectDraft);
    let cases: [(Change, &str); 7] = [
        (&|d| d.name = " ".into(), "invalid_name"),
        (&|d| d.slug = Some("a b".into()), "invalid_slug"),
        (
            &|d| d.policy_preset = "open".into(),
            "invalid_policy_preset",
        ),
        (
            &|d| d.agent_profile = "nobody".into(),
            "unknown_agent_profile",
        ),
        (&|d| d.root = "relative/path".into(), "invalid_root"),
        (&|d| d.root = file.to_str().unwrap().into(), "invalid_root"),
        (&|d| d.root.push_str("/missing/parent"), "invalid_root"),
    ];
    for (change, label) in cases {
        let mut draft = project(&root);
        change(&mut draft);
        let error = db.create_project(&draft, 2).expect_err(label);
        assert_eq!(error.label(), label);
    }
    assert!(!root.exists());
    assert!(db.list_projects(10).expect("list").is_empty());

    db.create_project(&project(&root), 2).expect("project");
    assert!(matches!(
        db.create_project(&project(&root), 3),
        Err(RegistryError::AlreadyExists)
    ));
    assert!(matches!(
        db.create_agent_profile(&profile("Helper"), 3),
        Err(RegistryError::AlreadyExists)
    ));
    // Custom has no definition yet and unknown levels are refused.
    for level in ["custom", "root"] {
        let mut draft = profile("Other");
        draft.autonomy_level = Some(level.into());
        let error = db.create_agent_profile(&draft, 3).expect_err(level);
        assert_eq!(error.label(), "invalid_autonomy_level");
    }
}
