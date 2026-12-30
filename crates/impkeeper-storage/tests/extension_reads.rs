//! Characterization tests for the WP09 visible-install, scope-rule and
//! activation read projection. Fixtures are disposable SQLite files with
//! deterministic rows; no live services or devices.

use std::path::PathBuf;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_extensions::{
    CatalogFilter, InstallScope, InstallState, OriginKind, ScopeContext, compute_permission_digest,
    parse_manifest,
};
use impkeeper_storage::{Database, ExtensionKey, StorageError};

const NOW: i64 = 1_767_225_600;
const MANIFEST: &str = include_str!("../../../fixtures/extensions/local_skill/manifest.json");

fn open_migrated_temp(dir: &tempfile::TempDir, name: &str) -> (Database, PathBuf) {
    let path = dir.path().join(name);
    let clock = FixedClock::new(NOW);
    let mut random = DeterministicRandom::new(11);
    drop(Database::open_migrated(&path, &clock, &mut random).expect("migrate"));
    (Database::open(&path).expect("open migrated"), path)
}

fn extension_label(error: StorageError) -> &'static str {
    match error {
        StorageError::Extension(label) => label,
        other => panic!("unexpected error: {other}"),
    }
}

fn manifest_with(id: &str, version: &str, name: &str) -> String {
    MANIFEST
        .replace("\"release-notes\"", &format!("\"{id}\""))
        .replace("\"1.0.0\"", &format!("\"{version}\""))
        .replace("\"Release notes\"", &format!("\"{name}\""))
}

fn insert_install(
    conn: &rusqlite::Connection,
    scope: &str,
    project_id: &str,
    id: &str,
    version: &str,
    manifest_json: &str,
    body: &str,
) -> i64 {
    let manifest = parse_manifest(manifest_json).expect("fixture manifest");
    let digest = compute_permission_digest(&manifest);
    let integrity = "b".repeat(64);
    conn.execute(
        "INSERT INTO extension_installs
            (install_scope, project_id, extension_id, version, extension_type,
             integrity_digest, permission_digest, origin_kind, state, manifest_json,
             instruction_body, file_count, installed_by, installed_at)
         VALUES (?1, ?2, ?3, ?4, 'skill', ?5, ?6, 'local_directory', 'installed_disabled',
                 ?7, ?8, 1, 'operator', ?9)",
        rusqlite::params![
            scope,
            project_id,
            id,
            version,
            integrity,
            digest,
            manifest_json,
            body,
            NOW
        ],
    )
    .expect("insert fixture install");
    conn.last_insert_rowid()
}

fn insert_activation(
    conn: &rusqlite::Connection,
    project_id: &str,
    install_seq: i64,
    scope_kind: &str,
    scope_id: &str,
    state: &str,
    approval_ref: Option<&str>,
) {
    conn.execute(
        "INSERT INTO extension_activations
            (project_id, install_seq, scope_kind, scope_id, state, approval_ref,
             updated_by, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'owner', ?7, ?7)",
        rusqlite::params![
            project_id,
            install_seq,
            scope_kind,
            scope_id,
            state,
            approval_ref,
            NOW
        ],
    )
    .expect("insert fixture activation");
}

fn project_key<'a>(id: &'a str, version: &'a str) -> ExtensionKey<'a> {
    ExtensionKey {
        scope: InstallScope::Project,
        extension_id: id,
        version,
    }
}

fn global_key<'a>(id: &'a str, version: &'a str) -> ExtensionKey<'a> {
    ExtensionKey {
        scope: InstallScope::Global,
        extension_id: id,
        version,
    }
}

#[test]
fn extension_install_reads_return_records_in_install_order_and_isolate_projects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, path) = open_migrated_temp(&dir, "extension-install-reads.sqlite");
    let (project_seq, global_seq, restricted_seq, foreign_seq) = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let project_seq = insert_install(
            &conn,
            "project",
            "project-a",
            "release-notes",
            "1.0.0",
            &manifest_with("release-notes", "1.0.0", "Release notes"),
            "PROJECT-A-BODY",
        );
        let global_seq = insert_install(
            &conn,
            "global",
            "",
            "release-notes",
            "2.0.0",
            &manifest_with("release-notes", "2.0.0", "Release notes"),
            "GLOBAL-BODY",
        );
        let restricted_seq = insert_install(
            &conn,
            "project",
            "project-a",
            "restricted-skill",
            "1.0.0",
            &manifest_with("restricted-skill", "1.0.0", "Restricted skill"),
            "RESTRICTED-BODY",
        );
        let foreign_seq = insert_install(
            &conn,
            "project",
            "project-b",
            "foreign-ext",
            "1.0.0",
            &manifest_with("foreign-ext", "1.0.0", "Foreign extension"),
            "FOREIGN-BODY",
        );
        (project_seq, global_seq, restricted_seq, foreign_seq)
    };
    assert!(project_seq > 0 && global_seq > project_seq);
    assert!(restricted_seq > global_seq && foreign_seq > restricted_seq);

    let manifest = parse_manifest(&manifest_with("release-notes", "1.0.0", "Release notes"))
        .expect("fixture manifest");
    let digest = compute_permission_digest(&manifest);

    let record = db
        .get_extension_install("project-a", &project_key("release-notes", "1.0.0"))
        .expect("own project install");
    assert_eq!(record.install_scope, InstallScope::Project);
    assert_eq!(record.project_id, "project-a");
    assert_eq!(record.extension_id, "release-notes");
    assert_eq!(record.version, "1.0.0");
    assert_eq!(record.extension_type.as_str(), "skill");
    assert_eq!(record.integrity_digest, "b".repeat(64));
    assert_eq!(record.permission_digest, digest);
    assert_eq!(record.origin, OriginKind::LocalDirectory);
    assert_eq!(record.state, InstallState::InstalledDisabled);
    assert_eq!(record.file_count, 1);
    assert_eq!(record.installed_by, "operator");
    assert_eq!(record.installed_at, NOW);
    assert_eq!(record.manifest.id, "release-notes");
    assert_eq!(record.manifest.name, "Release notes");
    assert_eq!(record.manifest.permissions.len(), 1);

    let global = db
        .get_extension_install("project-a", &global_key("release-notes", "2.0.0"))
        .expect("global install");
    assert_eq!(global.install_scope, InstallScope::Global);
    assert_eq!(global.project_id, "");
    assert_eq!(global.version, "2.0.0");

    assert_eq!(
        extension_label(
            db.get_extension_install("project-a", &project_key("foreign-ext", "1.0.0"))
                .expect_err("foreign install refused")
        ),
        "extension_not_found"
    );
    assert_eq!(
        extension_label(
            db.get_extension_install("project-b", &project_key("release-notes", "1.0.0"))
                .expect_err("project-a install invisible to project-b")
        ),
        "extension_not_found"
    );
    assert_eq!(
        extension_label(
            db.get_extension_install("project-a", &project_key("release-notes", "9.9.9"))
                .expect_err("missing version refused")
        ),
        "extension_not_found"
    );

    let installs = db
        .list_extension_installs("project-a", 256)
        .expect("visible installs");
    let order: Vec<(&str, &str, &str)> = installs
        .iter()
        .map(|record| {
            (
                record.extension_id.as_str(),
                record.version.as_str(),
                record.install_scope.as_str(),
            )
        })
        .collect();
    assert_eq!(
        order,
        vec![
            ("release-notes", "1.0.0", "project"),
            ("release-notes", "2.0.0", "global"),
            ("restricted-skill", "1.0.0", "project"),
        ]
    );

    let (overview, truncated) = db
        .list_extension_overview_bounded("project-a")
        .expect("overview projection");
    assert!(!truncated);
    let overview_order: Vec<(&str, &str, &str)> = overview
        .iter()
        .map(|row| {
            (
                row.extension_id.as_str(),
                row.version.as_str(),
                row.install_scope.as_str(),
            )
        })
        .collect();
    assert_eq!(
        overview_order, order,
        "identical install order and visibility"
    );

    let limited = db
        .list_extension_installs("project-a", 2)
        .expect("bounded installs");
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0].extension_id, "release-notes");
    assert_eq!(limited[0].version, "1.0.0");
    assert_eq!(limited[1].extension_id, "release-notes");
    assert_eq!(limited[1].install_scope, InstallScope::Global);

    let foreign_installs = db
        .list_extension_installs("project-b", 256)
        .expect("project-b installs");
    let foreign_order: Vec<(&str, &str, &str)> = foreign_installs
        .iter()
        .map(|record| {
            (
                record.extension_id.as_str(),
                record.version.as_str(),
                record.install_scope.as_str(),
            )
        })
        .collect();
    assert_eq!(
        foreign_order,
        vec![
            ("release-notes", "2.0.0", "global"),
            ("foreign-ext", "1.0.0", "project"),
        ]
    );

    assert_eq!(
        extension_label(
            db.list_extension_installs("project-a", 0)
                .expect_err("zero limit refused")
        ),
        "extension_limit"
    );
    assert_eq!(
        extension_label(
            db.list_extension_installs("project-a", 257)
                .expect_err("over-bound limit refused")
        ),
        "extension_limit"
    );
    assert_eq!(
        extension_label(
            db.list_extension_installs("", 10)
                .expect_err("empty project refused")
        ),
        "extension_identity"
    );
    assert_eq!(
        extension_label(
            db.get_extension_install("global", &project_key("release-notes", "1.0.0"))
                .expect_err("reserved project id refused")
        ),
        "extension_identity"
    );
    assert_eq!(
        extension_label(
            db.get_extension_install("project-a", &project_key("Bad Id", "1.0.0"))
                .expect_err("invalid extension id refused")
        ),
        "extension_identity"
    );
    assert_eq!(
        extension_label(
            db.get_extension_install("project-a", &project_key("release-notes", "1.0"))
                .expect_err("non-canonical version refused")
        ),
        "extension_identity"
    );
}

#[test]
fn extension_install_reads_refuse_corrupt_payload_and_missing_schema() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, path) = open_migrated_temp(&dir, "extension-install-corrupt.sqlite");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        // Stored version column disagrees with the manifest payload.
        let bad_manifest = manifest_with("release-notes", "2.0.0", "Release notes");
        insert_install(
            &conn,
            "project",
            "project-a",
            "release-notes",
            "1.0.0",
            &bad_manifest,
            "CORRUPT-BODY",
        );
    }

    assert_eq!(
        extension_label(
            db.get_extension_install("project-a", &project_key("release-notes", "1.0.0"))
                .expect_err("corrupt install refused")
        ),
        "extension_payload"
    );
    assert_eq!(
        extension_label(
            db.list_extension_installs("project-a", 10)
                .expect_err("corrupt projection refused")
        ),
        "extension_payload"
    );
    assert_eq!(
        extension_label(
            db.list_extension_overview_bounded("project-a")
                .expect_err("corrupt overview refused")
        ),
        "extension_payload"
    );
    assert_eq!(
        extension_label(
            db.list_extension_catalog(
                &ScopeContext::project("project-a"),
                &CatalogFilter::default()
            )
            .expect_err("corrupt catalog refused")
        ),
        "extension_payload"
    );

    let (bad_json_db, bad_json_path) =
        open_migrated_temp(&dir, "extension-install-bad-json.sqlite");
    {
        let conn = rusqlite::Connection::open(&bad_json_path).unwrap();
        conn.execute(
            "INSERT INTO extension_installs
                (install_scope, project_id, extension_id, version, extension_type,
                 integrity_digest, permission_digest, origin_kind, state, manifest_json,
                 instruction_body, file_count, installed_by, installed_at)
             VALUES ('project', 'project-a', 'release-notes', '1.0.0', 'skill',
                     ?1, ?2, 'local_directory', 'installed_disabled', 'not json',
                     'BAD-JSON-BODY', 1, 'operator', ?3)",
            rusqlite::params!["c".repeat(64), "d".repeat(64), NOW],
        )
        .unwrap();
    }
    assert_eq!(
        extension_label(
            bad_json_db
                .list_extension_installs("project-a", 10)
                .expect_err("malformed manifest json refused")
        ),
        "extension_payload"
    );

    // A database without the extension schema fails closed.
    let empty_path = dir.path().join("extension-no-schema.sqlite");
    let empty = Database::open(&empty_path).expect("open empty database");
    assert_eq!(
        extension_label(
            empty
                .list_extension_installs("project-a", 10)
                .expect_err("missing schema refused")
        ),
        "extension_schema"
    );
    assert_eq!(
        extension_label(
            empty
                .get_extension_install("project-a", &project_key("release-notes", "1.0.0"))
                .expect_err("missing schema refused")
        ),
        "extension_schema"
    );
    assert_eq!(
        extension_label(
            empty
                .list_extension_activations("project-a", 10)
                .expect_err("missing schema refused")
        ),
        "extension_schema"
    );
    assert_eq!(
        extension_label(
            empty
                .list_extension_catalog(
                    &ScopeContext::project("project-a"),
                    &CatalogFilter::default()
                )
                .expect_err("missing schema refused")
        ),
        "extension_schema"
    );
}

#[test]
fn extension_scope_rule_reads_order_rules_and_isolate_projects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, path) = open_migrated_temp(&dir, "extension-scope-reads.sqlite");
    let (project_seq, global_seq, foreign_seq) = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let project_seq = insert_install(
            &conn,
            "project",
            "project-a",
            "release-notes",
            "1.0.0",
            &manifest_with("release-notes", "1.0.0", "Release notes"),
            "PROJECT-A-BODY",
        );
        let global_seq = insert_install(
            &conn,
            "global",
            "",
            "release-notes",
            "2.0.0",
            &manifest_with("release-notes", "2.0.0", "Release notes"),
            "GLOBAL-BODY",
        );
        let foreign_seq = insert_install(
            &conn,
            "project",
            "project-b",
            "foreign-ext",
            "1.0.0",
            &manifest_with("foreign-ext", "1.0.0", "Foreign extension"),
            "FOREIGN-BODY",
        );
        // Insert out of lexical scope order so ordering is proven by the read.
        insert_activation(
            &conn,
            "project-a",
            project_seq,
            "task",
            "task-2",
            "active",
            Some("approval-task-2"),
        );
        insert_activation(
            &conn,
            "project-a",
            project_seq,
            "project",
            "project-a",
            "revoked",
            None,
        );
        insert_activation(
            &conn,
            "project-a",
            project_seq,
            "task",
            "task-1",
            "active",
            Some("approval-task-1"),
        );
        insert_activation(
            &conn,
            "project-a",
            project_seq,
            "agent",
            "agent-1",
            "deactivated",
            None,
        );
        insert_activation(
            &conn,
            "project-a",
            global_seq,
            "project",
            "project-a",
            "active",
            Some("approval-global"),
        );
        insert_activation(
            &conn,
            "project-b",
            foreign_seq,
            "project",
            "project-b",
            "active",
            Some("approval-foreign"),
        );
        (project_seq, global_seq, foreign_seq)
    };

    let activations = db
        .list_extension_activations("project-a", 256)
        .expect("project-a activations");
    let order: Vec<(&str, &str, &str, &str, &str, &str)> = activations
        .iter()
        .map(|record| {
            (
                record.extension_id.as_str(),
                record.version.as_str(),
                record.install_scope.as_str(),
                record.scope.kind.as_str(),
                record.scope.id.as_str(),
                record.state.as_str(),
            )
        })
        .collect();
    assert_eq!(
        order,
        vec![
            (
                "release-notes",
                "1.0.0",
                "project",
                "agent",
                "agent-1",
                "deactivated"
            ),
            (
                "release-notes",
                "1.0.0",
                "project",
                "project",
                "project-a",
                "revoked"
            ),
            (
                "release-notes",
                "1.0.0",
                "project",
                "task",
                "task-1",
                "active"
            ),
            (
                "release-notes",
                "1.0.0",
                "project",
                "task",
                "task-2",
                "active"
            ),
            (
                "release-notes",
                "2.0.0",
                "global",
                "project",
                "project-a",
                "active"
            ),
        ]
    );
    assert_eq!(activations[0].approval_ref, None);
    assert_eq!(activations[0].project_id, "project-a");
    assert_eq!(activations[0].updated_by, "owner");
    assert_eq!(activations[0].created_at, NOW);
    assert_eq!(activations[0].updated_at, NOW);
    assert_eq!(
        activations[2].approval_ref.as_deref(),
        Some("approval-task-1")
    );
    assert_eq!(
        activations[4].approval_ref.as_deref(),
        Some("approval-global")
    );

    let limited = db
        .list_extension_activations("project-a", 2)
        .expect("bounded activations");
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0].scope.kind.as_str(), "agent");
    assert_eq!(limited[1].scope.kind.as_str(), "project");

    let foreign = db
        .list_extension_activations("project-b", 256)
        .expect("project-b activations");
    assert_eq!(foreign.len(), 1);
    assert_eq!(foreign[0].extension_id, "foreign-ext");
    assert_eq!(foreign[0].scope.id, "project-b");
    assert_eq!(foreign[0].state.as_str(), "active");

    assert_eq!(
        extension_label(
            db.list_extension_activations("project-a", 0)
                .expect_err("zero limit refused")
        ),
        "extension_limit"
    );
    assert_eq!(
        extension_label(
            db.list_extension_activations("", 10)
                .expect_err("empty project refused")
        ),
        "extension_identity"
    );

    // An activation row in project-a that points at an install invisible to
    // project-a fails the projection instead of leaking the foreign install.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        insert_activation(
            &conn,
            "project-a",
            foreign_seq,
            "project",
            "project-a",
            "active",
            Some("approval-invisible"),
        );
    }
    assert_eq!(
        extension_label(
            db.list_extension_activations("project-a", 256)
                .expect_err("invisible install activation refused")
        ),
        "extension_payload"
    );
    assert!(project_seq > 0 && global_seq > project_seq && foreign_seq > global_seq);
}

#[test]
fn extension_catalog_scope_projection_orders_isolates_and_reports_availability() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, path) = open_migrated_temp(&dir, "extension-catalog-reads.sqlite");
    let (project_seq, global_seq, foreign_seq) = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let project_seq = insert_install(
            &conn,
            "project",
            "project-a",
            "release-notes",
            "1.0.0",
            &manifest_with("release-notes", "1.0.0", "Release notes"),
            "PROJECT-A-BODY",
        );
        let global_seq = insert_install(
            &conn,
            "global",
            "",
            "release-notes",
            "2.0.0",
            &manifest_with("release-notes", "2.0.0", "Release notes"),
            "GLOBAL-BODY",
        );
        let foreign_seq = insert_install(
            &conn,
            "project",
            "project-b",
            "foreign-ext",
            "1.0.0",
            &manifest_with("foreign-ext", "1.0.0", "Foreign extension"),
            "FOREIGN-BODY",
        );
        insert_activation(
            &conn,
            "project-a",
            project_seq,
            "project",
            "project-a",
            "active",
            Some("approval-project-a"),
        );
        insert_activation(
            &conn,
            "project-a",
            global_seq,
            "project",
            "project-a",
            "active",
            Some("approval-global"),
        );
        insert_activation(
            &conn,
            "project-b",
            foreign_seq,
            "project",
            "project-b",
            "active",
            Some("approval-foreign"),
        );
        (project_seq, global_seq, foreign_seq)
    };
    assert!(project_seq > 0 && global_seq > project_seq && foreign_seq > global_seq);

    let catalog = db
        .list_extension_catalog(
            &ScopeContext::project("project-a"),
            &CatalogFilter::default(),
        )
        .expect("catalog");
    let order: Vec<(&str, String, &str, &str)> = catalog
        .iter()
        .map(|entry| {
            (
                entry.metadata.extension_id.as_str(),
                entry.metadata.version.to_string(),
                entry.metadata.install_scope.as_str(),
                entry.availability.as_str(),
            )
        })
        .collect();
    assert_eq!(
        order,
        vec![
            ("release-notes", "1.0.0".to_string(), "project", "active"),
            ("release-notes", "2.0.0".to_string(), "global", "active"),
        ]
    );

    let exposure = db
        .extension_exposure(
            &ScopeContext::project("project-a"),
            &CatalogFilter::default(),
        )
        .expect("exposure");
    assert_eq!(exposure.items.len(), 2);
    assert_eq!(exposure.items[0].extension_id, "release-notes");
    assert_eq!(exposure.items[0].version.to_string(), "1.0.0");
    assert_eq!(exposure.items[1].version.to_string(), "2.0.0");

    // A narrower applicable rule can deny the install for that context only.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        insert_activation(
            &conn,
            "project-a",
            project_seq,
            "task",
            "task-1",
            "revoked",
            None,
        );
    }
    let denied = db
        .list_extension_catalog(
            &ScopeContext::project("project-a").with_task("task-1"),
            &CatalogFilter::default(),
        )
        .expect("task catalog");
    assert_eq!(denied.len(), 2);
    assert_eq!(denied[0].availability.as_str(), "denied");
    assert_eq!(denied[1].availability.as_str(), "active");

    let foreign_catalog = db
        .list_extension_catalog(
            &ScopeContext::project("project-b"),
            &CatalogFilter::default(),
        )
        .expect("project-b catalog");
    let foreign_order: Vec<(&str, &str)> = foreign_catalog
        .iter()
        .map(|entry| {
            (
                entry.metadata.extension_id.as_str(),
                entry.availability.as_str(),
            )
        })
        .collect();
    assert_eq!(
        foreign_order,
        vec![("foreign-ext", "active"), ("release-notes", "inactive")]
    );

    let invalid_filter = CatalogFilter {
        language: Some("not valid!".to_string()),
        ..CatalogFilter::default()
    };
    assert_eq!(
        extension_label(
            db.list_extension_catalog(&ScopeContext::project("project-a"), &invalid_filter)
                .expect_err("invalid filter refused")
        ),
        "extension_filter"
    );
    assert_eq!(
        extension_label(
            db.list_extension_catalog(&ScopeContext::project(""), &CatalogFilter::default())
                .expect_err("invalid context refused")
        ),
        "extension_scope_invalid"
    );
}
