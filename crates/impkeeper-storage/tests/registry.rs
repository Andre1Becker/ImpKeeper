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
        adopt: false,
        indexing: None,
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
    let created = db
        .create_project(&project(&root), 8, &[])
        .expect("project")
        .record;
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
    db.create_project(&project(&dir.path().join("one")), 2, &[])
        .expect("first");
    let existing = dir.path().join("two");
    std::fs::create_dir(&existing).expect("two");
    std::fs::write(existing.join("keep.txt"), "x").expect("file");
    let mut second = project(&existing);
    second.slug = Some("Existing_task-id".into());
    db.create_project(&second, 3, &[]).expect("second");
    assert_eq!(db.list_projects(10).expect("list").len(), 2);
    assert!(existing.join("keep.txt").is_file());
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
        let error = db.create_project(&draft, 2, &[]).expect_err(label);
        assert_eq!(error.label(), label);
    }
    assert!(!root.exists());
    assert!(db.list_projects(10).expect("list").is_empty());

    db.create_project(&project(&root), 2, &[]).expect("project");
    assert!(matches!(
        db.create_project(&project(&root), 3, &[]),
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

fn ready(dir: &std::path::Path) -> Database {
    let mut db = database(dir);
    db.create_agent_profile(&profile("Helper"), 1)
        .expect("profile");
    db
}

fn named(name: &str, root: &std::path::Path) -> ProjectDraft {
    ProjectDraft {
        name: name.into(),
        ..project(root)
    }
}

#[test]
fn roots_that_reach_home_service_state_or_another_project_are_refused() {
    let dir = tempdir().expect("dir");
    let state = dir.path().join("state");
    std::fs::create_dir(&state).expect("state dir");
    let mut db = ready(&state);
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    db.create_project(&named("taken", &dir.path().join("taken")), 2, &[])
        .expect("first");

    for (label, root) in [
        ("filesystem root", std::path::PathBuf::from("/")),
        ("home", home.clone()),
        ("above home", home.parent().expect("parent").to_path_buf()),
        ("contains the database", dir.path().to_path_buf()),
        ("database directory", state.clone()),
        ("same as another root", dir.path().join("taken")),
        ("inside another root", dir.path().join("taken/sub")),
        ("future session store", state.join("state.db.sessions")),
    ] {
        let existed = root.exists();
        let error = db
            .create_project(&named("other", &root), 3, &[])
            .expect_err(label);
        assert_eq!(error.label(), "invalid_root", "{label}");
        assert_eq!(root.exists(), existed, "{label}: nothing left behind");
    }
    assert_eq!(db.list_projects(10).expect("list").len(), 1);
}

#[test]
fn slugs_ignore_case() {
    let dir = tempdir().expect("dir");
    let mut db = ready(&dir.path().join(""));
    assert!(matches!(
        db.create_agent_profile(&profile("HELPER2"), 1)
            .and_then(|_| db.create_agent_profile(&profile("helper2"), 1)),
        Err(RegistryError::AlreadyExists)
    ));
    let roots = tempdir().expect("roots");
    db.create_project(&named("App", &roots.path().join("a")), 2, &[])
        .expect("first");
    let mut second = named("x", &roots.path().join("b"));
    second.slug = Some("APP".into());
    assert!(matches!(
        db.create_project(&second, 3, &[]),
        Err(RegistryError::AlreadyExists)
    ));
    assert!(!roots.path().join("b").exists());
}

#[test]
fn credential_shaped_text_is_never_stored() {
    let dir = tempdir().expect("dir");
    let mut db = database(dir.path());
    for secret in [
        format!("sk-ant-api03-{}", "a1".repeat(20)),
        format!("ghp_{}", "b2".repeat(18)),
        format!("AKIA{}", "C3".repeat(8)),
        "-----BEGIN OPENSSH PRIVATE KEY-----".to_string(),
    ] {
        let mut draft = profile("Leak");
        draft.instructions = Some(format!("Use key={secret}."));
        let error = db.create_agent_profile(&draft, 1).expect_err(&secret);
        assert_eq!(error.label(), "secret_in_record");
    }
    let mut draft = profile("Fine");
    draft.instructions = Some("Be task-oriented; ask-before-deleting.".into());
    db.create_agent_profile(&draft, 1).expect("plain words");
}

#[test]
fn a_protected_file_is_out_of_reach_and_stored_state_needs_adoption() {
    let dir = tempdir().expect("dir");
    let mut db = ready(&dir.path().join(""));
    let roots = tempdir().expect("roots");
    let vault = roots.path().join("keys/vault.bin");
    let mut draft = named("App", &roots.path().join("keys"));
    let error = db
        .create_project(&draft, 2, std::slice::from_ref(&vault))
        .expect_err("vault");
    assert_eq!(error.label(), "invalid_root");
    assert!(!roots.path().join("keys").exists());

    draft.root = roots.path().join("app").to_str().unwrap().into();
    db.create_task(
        "app",
        "task-1",
        &SystemClock,
        &impkeeper_core::redaction::Redactor::empty(),
    )
    .expect("task");
    let error = db.create_project(&draft, 2, &[]).expect_err("state");
    assert_eq!(error.label(), "project_has_state");
    let mut other_case = draft.clone();
    other_case.slug = Some("APP".into());
    other_case.adopt = true;
    let error = db.create_project(&other_case, 2, &[]).expect_err("case");
    assert_eq!(error.label(), "project_has_state");
    assert!(!roots.path().join("app").exists());
    draft.adopt = true;
    assert!(db.create_project(&draft, 2, &[]).expect("adopt").adopted);
}

#[test]
fn remote_roots_are_refused_before_anything_is_created() {
    use impkeeper_storage::registry::check_local_root;
    for root in [
        "ssh://host/path",
        "file:///srv/app",
        "\\\\host\\share",
        "//host/share",
        "\\/host",
        " //host/share",
        "user@host:/path",
        "host:path",
        "host:",
    ] {
        assert!(check_local_root(root).is_err(), "{root}");
    }
    for root in ["/srv/a:b", "app", "./a:b", "../app", "/srv//app"] {
        assert!(check_local_root(root).is_ok(), "{root}");
    }
    let dir = tempfile::tempdir().expect("dir");
    let mut db = database(dir.path());
    db.create_agent_profile(&profile("Helper"), 1)
        .expect("profile");
    // Absolute, so only the remote check can refuse it.
    let remote = format!("/{}/app", dir.path().display());
    let draft = named("App", std::path::Path::new(&remote));
    let error = db.create_project(&draft, 1, &[]).expect_err("refused");
    assert_eq!(error.label(), "invalid_root");
    assert!(!dir.path().join("app").exists());
    assert!(db.list_projects(10).expect("list").is_empty());
}

#[test]
fn indexing_filters_are_stored_and_invalid_ones_write_nothing() {
    use impkeeper_storage::registry::Indexing;
    let dir = tempfile::tempdir().expect("dir");
    let mut db = database(dir.path());
    db.create_agent_profile(&profile("Helper"), 1)
        .expect("profile");
    let mut draft = named("App", &dir.path().join("app"));
    let exclude = |value: String| {
        Some(Indexing {
            include: vec![],
            exclude: vec![value],
        })
    };
    let token = format!("docs/ghp_{}", "a".repeat(36));
    for (value, label) in [
        (String::new(), "invalid_indexing"),
        ("/etc/**".into(), "invalid_indexing"),
        ("a/../b".into(), "invalid_indexing"),
        ("a\\b".into(), "invalid_indexing"),
        ("a\nb".into(), "invalid_indexing"),
        (" a".into(), "invalid_indexing"),
        ("ssh://host".into(), "invalid_indexing"),
        ("a".repeat(257), "invalid_indexing"),
        (token, "secret_in_record"),
    ] {
        draft.indexing = exclude(value.clone());
        let error = db.create_project(&draft, 1, &[]).expect_err("refused");
        assert_eq!(error.label(), label, "{value:?}");
    }
    draft.indexing = Some(Indexing {
        include: vec!["a".into(); 33],
        exclude: vec![],
    });
    assert!(db.create_project(&draft, 1, &[]).is_err());
    assert!(!dir.path().join("app").exists());

    let wanted = Some(Indexing {
        include: vec!["src/**".into()],
        exclude: vec!["**/*.snap".into()],
    });
    draft.indexing = wanted.clone();
    db.create_project(&draft, 1, &[]).expect("created");
    assert_eq!(db.list_projects(10).expect("list")[0].indexing, wanted);
    let (project, _) = db.project_with_profile("app").expect("read").expect("row");
    assert_eq!(project.indexing, wanted);
}

#[test]
fn an_empty_opt_in_is_kept_and_older_schemas_read_as_not_opted_in() {
    use impkeeper_storage::registry::Indexing;
    let dir = tempdir().expect("dir");
    let mut db = database(dir.path());
    db.create_agent_profile(&profile("Helper"), 1)
        .expect("profile");
    let mut draft = named("App", &dir.path().join("app"));
    draft.indexing = Some(serde_json::from_str::<Indexing>("{}").expect("empty"));
    db.create_project(&draft, 1, &[]).expect("created");
    let empty = Some(Indexing {
        include: vec![],
        exclude: vec![],
    });
    assert_eq!(db.list_projects(10).expect("list")[0].indexing, empty);

    // A database before migration 0047, which a read-only open cannot migrate.
    let path = dir.path().join("state.db");
    rusqlite::Connection::open(&path)
        .expect("open")
        .execute("ALTER TABLE projects DROP COLUMN indexing", [])
        .expect("drop");
    let old = Database::open_read_only(&path).expect("read only");
    assert_eq!(old.list_projects(10).expect("list")[0].indexing, None);
    let (project, _) = old.project_with_profile("app").expect("read").expect("row");
    assert_eq!(project.indexing, None);
}
