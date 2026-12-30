//! `impkeeper project` and `impkeeper profile` (WP18 slice 1, registry
//! contracts). Creation is an owner action on the service host and is audited
//! before and after the write. A failed entry after the write is reported as
//! `audit_incomplete`, because the record exists.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::{Args, Subcommand};
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::ids::SystemRandom;
use impkeeper_security::audit::{AuditAction, AuditInput, AuditLog};
use impkeeper_storage::autonomy::AutonomyScope;
use impkeeper_storage::db::Database;
use impkeeper_storage::error::StorageError;
use impkeeper_storage::registry::{
    AUTONOMY_LEVELS, AgentProfile, AgentProfileDraft, PlannedProject, ProjectDraft,
    check_local_root, paths_overlap,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) mod wizard;

type Failure = Box<dyn std::error::Error>;

pub(crate) const MANIFEST_VERSION: u32 = 1;
pub(crate) const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const LIST_LIMIT: usize = 1000;

/// Versioned manifest; the sections are shared with the later `setup` command.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    #[serde(default)]
    agent_profiles: Vec<AgentProfileDraft>,
    #[serde(default)]
    projects: Vec<ProjectDraft>,
}

#[derive(Debug, Args)]
pub struct Target {
    /// State database.
    #[arg(long)]
    db: PathBuf,
    /// Audit database, separate from the state database.
    #[arg(long)]
    audit_db: PathBuf,
    /// Show the validated records without writing anything.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Debug, Args)]
pub struct ProjectArgs {
    #[command(subcommand)]
    command: ProjectCommand,
}

#[derive(Debug, Subcommand)]
enum ProjectCommand {
    /// Create a project from flags, a manifest or terminal questions.
    New(NewProject),
    /// List projects.
    List {
        #[arg(long)]
        db: PathBuf,
    },
}

#[derive(Debug, Args)]
struct NewProject {
    #[command(flatten)]
    target: Target,
    #[arg(long, conflicts_with_all = ["name", "slug", "root", "policy_preset", "agent_profile", "adopt"])]
    manifest: Option<PathBuf>,
    #[arg(long)]
    name: Option<String>,
    /// Project id; derived from the name when absent.
    #[arg(long)]
    slug: Option<String>,
    /// Existing directory, or a new one inside an existing directory.
    #[arg(long)]
    root: Option<String>,
    /// local_only, approved_providers, standard or restricted.
    #[arg(long)]
    policy_preset: Option<String>,
    #[arg(long)]
    agent_profile: Option<String>,
    /// Take over state already stored under this project id.
    #[arg(long)]
    adopt: bool,
}

#[derive(Debug, Args)]
pub struct ProfileArgs {
    #[command(subcommand)]
    command: ProfileCommand,
}

#[derive(Debug, Subcommand)]
enum ProfileCommand {
    /// Create an agent profile from flags, a manifest or terminal questions.
    New(NewProfile),
    /// List agent profiles.
    List {
        #[arg(long)]
        db: PathBuf,
    },
}

#[derive(Debug, Args)]
struct NewProfile {
    #[command(flatten)]
    target: Target,
    #[arg(long, conflicts_with_all = ["name", "slug", "instructions", "preferred_model", "autonomy_level"])]
    manifest: Option<PathBuf>,
    #[arg(long)]
    name: Option<String>,
    #[arg(long)]
    slug: Option<String>,
    /// Persona and instructions.
    #[arg(long)]
    instructions: Option<String>,
    #[arg(long)]
    preferred_model: Option<String>,
    /// observer, assistant, developer, operator or autonomous (default).
    #[arg(long)]
    autonomy_level: Option<String>,
}

#[derive(Debug, Args)]
pub struct AutonomyArgs {
    #[command(subcommand)]
    command: AutonomyCommand,
}

#[derive(Debug, Subcommand)]
enum AutonomyCommand {
    /// Print a stored override and, for a project, the effective level.
    Show {
        #[command(flatten)]
        of: AutonomyTarget,
        #[arg(long)]
        db: PathBuf,
    },
    /// Set a persistent override; writes nothing without `--confirm`.
    Set {
        #[command(flatten)]
        change: AutonomyChange,
        /// observer, assistant, developer, operator or autonomous.
        #[arg(long)]
        level: String,
    },
    /// Remove an override; writes nothing without `--confirm`.
    Clear {
        #[command(flatten)]
        change: AutonomyChange,
    },
}

#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
struct AutonomyTarget {
    #[arg(long)]
    project: Option<String>,
    #[arg(long)]
    profile: Option<String>,
}

#[derive(Debug, Args)]
struct AutonomyChange {
    #[command(flatten)]
    of: AutonomyTarget,
    #[arg(long)]
    db: PathBuf,
    #[arg(long)]
    audit_db: PathBuf,
    /// Write the shown change.
    #[arg(long)]
    confirm: bool,
}

impl AutonomyTarget {
    fn scope(&self) -> (AutonomyScope, &str) {
        match (&self.project, &self.profile) {
            (Some(slug), _) => (AutonomyScope::Project, slug),
            (None, slug) => (AutonomyScope::Profile, slug.as_deref().unwrap_or_default()),
        }
    }
}

pub fn autonomy(args: AutonomyArgs) -> Result<Value, Failure> {
    let (change, level) = match args.command {
        AutonomyCommand::Show { of, db } => {
            let db = read(&db)?;
            let (scope, slug) = of.scope();
            let stored = db.autonomy_override(scope, slug)?;
            let mut report = json!({
                "scope": scope.as_str(),
                "slug": stored.slug,
                "override": stored.level,
            });
            if scope == AutonomyScope::Project {
                let effective = db.effective_autonomy(&stored.slug)?;
                report["effective"] = json!(effective.level);
                report["source"] = json!(effective.source);
            }
            return Ok(report);
        }
        AutonomyCommand::Set { change, level } => (change, Some(level)),
        AutonomyCommand::Clear { change } => (change, None),
    };
    if level
        .as_deref()
        .is_some_and(|level| !AUTONOMY_LEVELS.contains(&level))
    {
        return Err("invalid_autonomy_level".into());
    }
    if std::path::absolute(&change.db)? == std::path::absolute(&change.audit_db)? {
        return Err("audit database must differ from the state database".into());
    }
    if !change.db.exists() {
        return Err("state database unavailable".into());
    }
    let (scope, slug) = change.of.scope();
    // A plan reads only; the write path migrates first.
    let mut db = if change.confirm {
        Database::open_migrated(&change.db, &SystemClock, &mut SystemRandom)?
    } else {
        read(&change.db)?
    };
    let previous = db.autonomy_override(scope, slug)?;
    let mut detail = json!({
        "scope": scope.as_str(),
        "slug": previous.slug,
        "previous": previous.level,
        "level": level,
    });
    if !change.confirm {
        detail["written"] = json!(false);
        return Ok(detail);
    }
    let audit = AuditLog::open(&change.audit_db, Arc::new(SystemClock))
        .map_err(|_| "audit database unavailable; nothing changed")?;
    let target = if level.is_some() {
        "autonomy set"
    } else {
        "autonomy clear"
    };
    let project = (scope == AutonomyScope::Project).then_some(previous.slug.as_str());
    record(&audit, target, project, "started", &detail)?;
    if let Err(error) = db.set_autonomy_override(
        scope,
        &previous.slug,
        level.as_deref(),
        previous.level,
        SystemClock.now_unix_seconds(),
    ) {
        if record(&audit, target, project, "failed", &detail).is_err() {
            eprintln!("warning: not changed, and the closing audit entry failed");
        }
        return Err(error.into());
    }
    if record(&audit, target, project, "allowed", &detail).is_err() {
        eprintln!("warning: changed, but the audit entry after the write failed");
        detail["audit_incomplete"] = json!(true);
    }
    detail["written"] = json!(true);
    Ok(detail)
}

fn manifest(path: &Path) -> Result<Manifest, Failure> {
    let size = std::fs::metadata(path)
        .map_err(|_| "manifest unreadable")?
        .len();
    if size > MAX_MANIFEST_BYTES {
        return Err("invalid_manifest: too large".into());
    }
    let text = std::fs::read_to_string(path).map_err(|_| "manifest unreadable")?;
    let manifest: Manifest =
        toml::from_str(&text).map_err(|error| format!("invalid_manifest: {}", error.message()))?;
    if manifest.version != MANIFEST_VERSION {
        return Err("unsupported_manifest_version".into());
    }
    Ok(manifest)
}

/// Manifest roots are relative to the manifest, flag roots to the current
/// directory.
pub(crate) fn absolute(base: &Path, root: &str) -> Result<String, Failure> {
    if root.is_empty() {
        return Err("invalid_root".into());
    }
    std::path::absolute(base.join(root))
        .ok()
        .and_then(|path| path.to_str().map(str::to_string))
        .ok_or_else(|| "invalid_root".into())
}

/// A project root: a remote form is refused before it could pass as a
/// relative name under `base`.
pub(crate) fn project_root(base: &Path, root: &str) -> Result<String, Failure> {
    check_local_root(root)?;
    absolute(base, root)
}

pub fn project(args: ProjectArgs) -> Result<Value, Failure> {
    let new = match args.command {
        ProjectCommand::List { db } => {
            return Ok(listing(
                "projects",
                read(&db)?.list_projects(LIST_LIMIT + 1)?,
            ));
        }
        ProjectCommand::New(new) => new,
    };
    require_activated(&new.target, "project new")?;
    if new.manifest.is_none() {
        let flags = [
            ("--name", new.name.is_some()),
            ("--root", new.root.is_some()),
            ("--policy-preset", new.policy_preset.is_some()),
            ("--agent-profile", new.agent_profile.is_some()),
        ];
        if flags.iter().all(|f| !f.1) && new.slug.is_none() && !new.adopt {
            return wizard::project(&new.target);
        }
        require_options(&flags)?;
    }
    let (mut drafts, base) = match &new.manifest {
        Some(path) => {
            let manifest = manifest(path)?;
            if !manifest.agent_profiles.is_empty() {
                return Err("unexpected_section: agent_profiles".into());
            }
            let base = path.parent().unwrap_or(Path::new("")).to_path_buf();
            (manifest.projects, base)
        }
        None => (
            vec![ProjectDraft {
                name: new.name.unwrap_or_default(),
                slug: new.slug,
                root: new.root.unwrap_or_default(),
                policy_preset: new.policy_preset.unwrap_or_default(),
                agent_profile: new.agent_profile.unwrap_or_default(),
                adopt: new.adopt,
                indexing: None,
            }],
            PathBuf::new(),
        ),
    };
    for draft in &mut drafts {
        draft.root = project_root(&base, &draft.root)?;
    }

    // Validate every entry before the first write.
    let protected = [new.target.db.clone(), new.target.audit_db.clone()];
    let existing = existing(&new.target.db)?;
    let mut planned = Vec::new();
    let mut slugs = HashSet::new();
    let mut roots: Vec<PathBuf> = Vec::new();
    for draft in &drafts {
        let now = SystemClock.now_unix_seconds();
        draft.resolve(now)?;
        // Without a registry there is no profile to refer to.
        let plan = existing.as_ref().ok_or("unknown_agent_profile")?;
        let plan = plan.plan_project(draft, now, &protected)?;
        if !slugs.insert(plan.record.slug.to_ascii_lowercase()) {
            return Err("already_exists".into());
        }
        let root = PathBuf::from(&plan.record.root);
        if roots.iter().any(|other| paths_overlap(other, &root)) {
            return Err("invalid_root".into());
        }
        roots.push(root);
        planned.push(plan);
    }
    apply(
        &new.target,
        "projects",
        &planned,
        |db, audit, incomplete| {
            drafts
                .iter()
                .zip(&planned)
                .map(|(draft, plan)| create_project(db, audit, draft, plan, &protected, incomplete))
                .collect()
        },
    )
}

/// Q303: no record is created for a user before setup is activated. `setup`
/// itself calls the audited creations below directly.
fn require_activated(target: &Target, command: &str) -> Result<(), Failure> {
    if target
        .db
        .try_exists()
        .map_err(|_| "setup_record_unavailable")?
    {
        match read(&target.db)?.require_setup_activated() {
            Ok(()) => return Ok(()),
            Err(StorageError::SetupIncomplete) => (),
            Err(_) => return Err("setup_record_unavailable".into()),
        }
    }
    // Never open the state database (or an alias/sidecar) as the refusal's audit log.
    let separate = !target.dry_run
        && crate::vault_command::separate_store_paths(
            &[],
            &[("db", &target.db), ("audit_db", &target.audit_db)],
        )
        .is_ok();
    if separate {
        AuditLog::open(&target.audit_db, Arc::new(SystemClock))
            .and_then(|audit| {
                audit.append(AuditInput {
                    project_id: None,
                    actor: "operator-host".into(),
                    action: AuditAction::BlockedAction,
                    target: command.into(),
                    outcome: "denied".into(),
                    detail: json!({"reason": "setup.incomplete"}),
                })
            })
            .map_err(|_| "setup.incomplete (audit write failed)")?;
    }
    Err("setup.incomplete".into())
}

/// Field flags replace the questions only when the required ones are all given.
fn require_options(flags: &[(&str, bool)]) -> Result<(), Failure> {
    match flags.iter().find(|f| !f.1) {
        Some((flag, _)) => Err(format!("missing_option: {flag}").into()),
        None => Ok(()),
    }
}

/// One audited creation of a validated project.
pub(crate) fn create_project(
    db: &mut Database,
    audit: &AuditLog,
    draft: &ProjectDraft,
    plan: &PlannedProject,
    protected: &[PathBuf],
    incomplete: &mut Vec<String>,
) -> Result<PlannedProject, Failure> {
    let record_of = &plan.record;
    let detail = json!({
        "slug": record_of.slug,
        "root": record_of.root,
        "policy_preset": record_of.policy_preset,
        "agent_profile": record_of.agent_profile,
        "adopted": plan.adopted,
    });
    let slug = Some(record_of.slug.as_str());
    record(audit, "project new", slug, "started", &detail)?;
    let project = db.create_project(draft, record_of.created_at, protected)?;
    if record(audit, "project new", slug, "allowed", &detail).is_err() {
        incomplete.push(record_of.slug.clone());
    }
    Ok(project)
}

pub fn profile(args: ProfileArgs) -> Result<Value, Failure> {
    let new = match args.command {
        ProfileCommand::List { db } => {
            return Ok(listing(
                "agent_profiles",
                read(&db)?.list_agent_profiles(LIST_LIMIT + 1)?,
            ));
        }
        ProfileCommand::New(new) => new,
    };
    require_activated(&new.target, "profile new")?;
    if new.manifest.is_none() {
        let others = [
            &new.slug,
            &new.instructions,
            &new.preferred_model,
            &new.autonomy_level,
        ];
        if new.name.is_none() && others.iter().all(|o| o.is_none()) {
            return wizard::profile(&new.target);
        }
        require_options(&[("--name", new.name.is_some())])?;
    }
    let drafts = match &new.manifest {
        Some(path) => {
            let manifest = manifest(path)?;
            if !manifest.projects.is_empty() {
                return Err("unexpected_section: projects".into());
            }
            manifest.agent_profiles
        }
        None => vec![AgentProfileDraft {
            name: new.name.unwrap_or_default(),
            slug: new.slug,
            instructions: new.instructions,
            preferred_model: new.preferred_model,
            autonomy_level: new.autonomy_level,
        }],
    };
    let existing = existing(&new.target.db)?;
    let mut planned = Vec::new();
    let mut slugs = HashSet::new();
    for draft in &drafts {
        let profile = draft.resolve(SystemClock.now_unix_seconds())?;
        let taken = match &existing {
            Some(db) => db.has_agent_profile(&profile.slug)?,
            None => false,
        };
        if taken || !slugs.insert(profile.slug.to_ascii_lowercase()) {
            return Err("already_exists".into());
        }
        planned.push(profile);
    }
    apply(
        &new.target,
        "agent_profiles",
        &planned,
        |db, audit, incomplete| {
            drafts
                .iter()
                .zip(&planned)
                .map(|(draft, plan)| create_profile(db, audit, draft, plan, incomplete))
                .collect()
        },
    )
}

/// One audited creation of a validated agent profile.
pub(crate) fn create_profile(
    db: &mut Database,
    audit: &AuditLog,
    draft: &AgentProfileDraft,
    plan: &AgentProfile,
    incomplete: &mut Vec<String>,
) -> Result<AgentProfile, Failure> {
    let detail = json!({
        "slug": plan.slug,
        "autonomy_level": plan.autonomy_level,
    });
    record(audit, "profile new", None, "started", &detail)?;
    let profile = db.create_agent_profile(draft, plan.created_at)?;
    if record(audit, "profile new", None, "allowed", &detail).is_err() {
        incomplete.push(plan.slug.clone());
    }
    Ok(profile)
}

/// The database to validate against; `None` while it has no registry yet (the
/// write path migrates it).
fn existing(db: &Path) -> Result<Option<Database>, Failure> {
    if !db.exists() {
        return Ok(None);
    }
    let db = read(db)?;
    Ok(db.schema_version().is_ok_and(|v| v >= 42).then_some(db))
}

fn read(db: &Path) -> Result<Database, Failure> {
    Database::open_read_only(db).map_err(|_| "state database unavailable".into())
}

/// Reports the plan for a dry run; otherwise opens both databases and writes.
fn apply<T: Serialize>(
    target: &Target,
    section: &str,
    planned: &[T],
    write: impl FnOnce(&mut Database, &AuditLog, &mut Vec<String>) -> Result<Vec<T>, Failure>,
) -> Result<Value, Failure> {
    if planned.is_empty() {
        return Err("invalid_manifest: nothing to create".into());
    }
    if target.dry_run {
        return Ok(json!({"dry_run": true, "create": {section: planned}}));
    }
    apply_report(target, |db, audit, incomplete| {
        Ok(json!({section: write(db, audit, incomplete)?}))
    })
}

/// Opens both databases, writes and reports what was created.
fn apply_report(
    target: &Target,
    write: impl FnOnce(&mut Database, &AuditLog, &mut Vec<String>) -> Result<Value, Failure>,
) -> Result<Value, Failure> {
    if std::path::absolute(&target.db)? == std::path::absolute(&target.audit_db)? {
        return Err("audit database must differ from the state database".into());
    }
    let audit = AuditLog::open(&target.audit_db, Arc::new(SystemClock))
        .map_err(|_| "audit database unavailable; nothing changed")?;
    let mut db = Database::open_migrated(&target.db, &SystemClock, &mut SystemRandom)?;
    let mut incomplete = Vec::new();
    let created = write(&mut db, &audit, &mut incomplete)?;
    let mut report = json!({"dry_run": false, "created": created});
    if !incomplete.is_empty() {
        eprintln!(
            "warning: created, but the audit entry after the write failed: {}",
            incomplete.join(", ")
        );
        report["audit_incomplete"] = json!(incomplete);
    }
    Ok(report)
}

fn listing<T: Serialize>(key: &str, mut rows: Vec<T>) -> Value {
    let truncated = rows.len() > LIST_LIMIT;
    rows.truncate(LIST_LIMIT);
    json!({key: rows, "truncated": truncated})
}

pub(crate) fn record(
    audit: &AuditLog,
    target: &str,
    project: Option<&str>,
    outcome: &str,
    detail: &Value,
) -> Result<(), Failure> {
    audit
        .append(AuditInput {
            project_id: project.map(str::to_string),
            actor: "operator-host".into(),
            action: AuditAction::PolicyChange,
            target: target.into(),
            outcome: outcome.into(),
            detail: detail.clone(),
        })
        .map(|_| ())
        .map_err(|_| "audit write failed".into())
}
