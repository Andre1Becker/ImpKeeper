//! `impkeeper setup`, `impkeeper setup status` and the bare interactive start
//! (WP01, setup contracts). The whole manifest is validated before the first
//! write. Each step then commits on its own through an existing audited path,
//! so an interrupted run resumes; completed steps are checked again. Without a
//! manifest the [`wizard`] asks for the same values on a terminal; `impkeeper`
//! without a subcommand on a terminal is the interactive start (Q297).

use std::collections::HashSet;
use std::fs::{File, OpenOptions, TryLockError};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Args, Subcommand};
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::ids::SystemRandom;
use impkeeper_security::audit::AuditLog;
use impkeeper_security::enrollment::{
    generate_enrollment_token, read_enrollment_token_file, write_new_enrollment_token_file,
};
use impkeeper_security::secret_input::{read_owner_only_passphrase_file, validate_secret_path};
use impkeeper_security::vault::{UnlockMode, VaultPath};
use impkeeper_storage::db::Database;
use impkeeper_storage::registry::{
    AgentProfile, AgentProfileDraft, PlannedProject, ProjectDraft, canonical_path, paths_overlap,
};
use impkeeper_storage::setup::SetupRecord;
use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::doctor;
use crate::registry_command::{
    MANIFEST_VERSION, MAX_MANIFEST_BYTES, absolute, create_profile, create_project, project_root,
    record,
};
use crate::vault_command::{self, VaultArgs, VaultCommand, VaultInitArgs, separate_store_paths};

mod api;
mod defaults;
mod provider;
mod wizard;

use defaults::{BudgetSection, Defaults, PrivacySection, same_detail};
use provider::{Installation, Provider, ProviderSection};

pub use api::ApiSetup;

type Failure = Box<dyn std::error::Error>;

/// More records than the registry lists at once are never needed here.
const LIST_LIMIT: usize = 100_000;
const ACTOR: &str = "operator-host";

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
pub struct SetupArgs {
    #[command(subcommand)]
    command: Option<SetupCommand>,
    /// Version 1 setup manifest (TOML); without it the values are asked for
    /// on a terminal.
    #[arg(long)]
    manifest: Option<PathBuf>,
    /// State database.
    #[arg(long, required = true)]
    db: Option<PathBuf>,
    /// Audit database, separate from the state database.
    #[arg(long, required = true)]
    audit_db: Option<PathBuf>,
    /// Validate and show the plan without writing anything.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Debug, Subcommand)]
enum SetupCommand {
    /// Show the recorded setup state (read-only; external files are not checked).
    Status {
        #[arg(long)]
        db: PathBuf,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    deployment_mode: String,
    /// The non-interactive form of the Q299 review.
    activate: bool,
    owner_authentication: OwnerAuthentication,
    vault: VaultSection,
    #[serde(default)]
    agent_profiles: Vec<AgentProfileDraft>,
    #[serde(default)]
    projects: Vec<ProjectDraft>,
    #[serde(default)]
    provider: Option<ProviderSection>,
    #[serde(default)]
    privacy: Option<PrivacySection>,
    #[serde(default)]
    budget: Option<BudgetSection>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerAuthentication {
    enrollment_token_file: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultSection {
    file: String,
    passphrase_file: String,
    unlock_mode: String,
}

pub fn run(args: SetupArgs) -> Result<Value, Failure> {
    if let Some(SetupCommand::Status { db }) = args.command {
        return status(&db);
    }
    let (Some(db), Some(audit_db)) = (args.db, args.audit_db) else {
        return Err("--db and --audit-db are required".into());
    };
    let Some(manifest) = args.manifest else {
        return wizard::run(&db, &audit_db, args.dry_run);
    };
    let plan = Plan::from_file(&manifest, &db, &audit_db)?;
    if args.dry_run {
        return Ok(plan.preview());
    }
    // The first pass keeps a refused manifest from writing even the lock file.
    // The plan that is applied is validated again while the lock is held.
    let _lock = lock(&db)?;
    Plan::from_file(&manifest, &db, &audit_db)?.apply()
}

/// The default data directory of a bare interactive start: `$XDG_DATA_HOME/impkeeper`
/// when `XDG_DATA_HOME` is an absolute path, otherwise `$HOME/.local/share/impkeeper`.
fn default_data_dir() -> Result<PathBuf, Failure> {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        let path = PathBuf::from(xdg);
        if path.is_absolute() {
            return Ok(path.join("impkeeper"));
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or("data_dir_unavailable")?;
    Ok(home.join(".local").join("share").join("impkeeper"))
}

/// Q297: an interactive start without a subcommand runs the first-run wizard on
/// `service.sqlite` and `audit.db` in the default data directory when its setup
/// record is missing or partial, and prints the setup state when it is activated.
/// The caller has already checked that standard input and standard error are
/// terminals.
pub fn interactive_start() -> Result<ExitCode, Failure> {
    let directory = default_data_dir()?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)
        .map_err(|_| "data_dir_unavailable")?;
    // Links above the data directory are resolved first: the database opens
    // refuse a symlinked path.
    let directory = std::fs::canonicalize(&directory).map_err(|_| "data_dir_unavailable")?;
    let db = directory.join("service.sqlite");
    let audit_db = directory.join("audit.db");
    if stored_record(&db)?
        .as_ref()
        .is_some_and(|record| record.activated_at.is_some())
    {
        println!("{}", serde_json::to_string(&status(&db)?)?);
        return Ok(ExitCode::SUCCESS);
    }
    // An unusable directory is refused before the first question, with the rule
    // the wizard applies to the parents of the files it writes.
    impkeeper_security::vault::open_trusted_parent(&db).map_err(|_| "invalid_path: db")?;
    eprintln!("ImpKeeper data directory: {}", directory.display());
    let report = wizard::run(&db, &audit_db, false)?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(ExitCode::SUCCESS)
}

fn lock_path(db: &Path) -> PathBuf {
    beside(db, ".setup-lock")
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut path = path.as_os_str().to_os_string();
    path.push(suffix);
    path.into()
}

/// One setup run per state database. The lock ends with the returned file.
fn lock(db: &Path) -> Result<File, Failure> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(lock_path(db))
        .map_err(|_| "setup lock unavailable")?;
    file.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => "setup_in_progress",
        TryLockError::Error(_) => "setup lock unavailable",
    })?;
    Ok(file)
}

/// The path with its links resolved, and its own name in the resolved parent,
/// so that neither a link nor its target lies inside a project root.
fn locations(path: &Path) -> Vec<PathBuf> {
    let mut found = vec![canonical_path(path)];
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        found.push(canonical_path(parent).join(name));
    }
    found
}

fn status(db: &Path) -> Result<Value, Failure> {
    let record = stored_record(db)?;
    let (state, missing) = match &record {
        None => (
            "not_started",
            impkeeper_storage::setup::SETUP_STEPS.to_vec(),
        ),
        Some(record) if record.activated_at.is_some() => ("activated", Vec::new()),
        Some(record) => ("partial", record.missing_steps()),
    };
    Ok(json!({"state": state, "missing_steps": missing, "record": record}))
}

fn read_only(db: &Path) -> Result<Database, Failure> {
    Database::open_read_only(db).map_err(|_| "state database unavailable".into())
}

fn stored_record(db: &Path) -> Result<Option<SetupRecord>, Failure> {
    if !db.exists() {
        return Ok(None);
    }
    Ok(read_only(db)?.setup_record()?)
}

fn read_manifest(path: &Path) -> Result<String, Failure> {
    let size = std::fs::metadata(path)
        .map_err(|_| "manifest unreadable")?
        .len();
    if size > MAX_MANIFEST_BYTES {
        return Err("invalid_manifest: too large".into());
    }
    Ok(std::fs::read_to_string(path).map_err(|_| "manifest unreadable")?)
}

/// Parse errors name the line only: the parser's message can quote a value.
fn parse(text: &str) -> Result<Manifest, Failure> {
    Ok(toml::from_str(text).map_err(|error| {
        let start = error.span().map_or(0, |span| span.start);
        let line = 1 + text
            .get(..start)
            .map_or(0, |head| head.matches('\n').count());
        format!("invalid_manifest: line {line}")
    })?)
}

/// A validated manifest together with what is already stored.
struct Plan {
    db: PathBuf,
    audit_db: PathBuf,
    deployment_mode: String,
    token_file: PathBuf,
    token_exists: bool,
    vault_file: PathBuf,
    passphrase_file: PathBuf,
    vault_exists: bool,
    /// Files no project root may reach.
    protected: Vec<PathBuf>,
    /// The draft, its validated record and whether it is already stored.
    profiles: Vec<(AgentProfileDraft, AgentProfile, bool)>,
    projects: Vec<(ProjectDraft, PlannedProject, bool)>,
    provider: Option<Provider>,
    defaults: Defaults,
    /// Slugs whose route-scope row is already stored.
    scoped: HashSet<String>,
}

impl Plan {
    fn from_file(manifest: &Path, db: &Path, audit_db: &Path) -> Result<Self, Failure> {
        let base = std::path::absolute(manifest)?;
        let base = base.parent().unwrap_or(Path::new("/"));
        Self::validate(|| read_manifest(manifest), base, db, audit_db, None, &[])
    }

    /// `typed` is the passphrase of a passphrase file that is still to be
    /// written; without it the file is read. `reserved` are further files no
    /// project root may reach and no secret input may name (those of a running
    /// service).
    fn validate(
        text: impl FnOnce() -> Result<String, Failure>,
        base: &Path,
        db: &Path,
        audit_db: &Path,
        typed: Option<&str>,
        reserved: &[PathBuf],
    ) -> Result<Self, Failure> {
        let record = stored_record(db)?;
        if record.as_ref().is_some_and(|r| r.activated_at.is_some()) {
            return Err("already_activated".into());
        }
        let text = text()?;
        let manifest = parse(&text)?;
        if manifest.version != MANIFEST_VERSION {
            return Err("unsupported_manifest_version".into());
        }
        if !matches!(manifest.deployment_mode.as_str(), "local" | "headless") {
            return Err("invalid_deployment_mode".into());
        }
        if manifest.vault.unlock_mode != "manual" {
            return Err("unsupported_unlock_mode: only manual is supported".into());
        }
        if !manifest.activate {
            return Err("activation_not_confirmed".into());
        }
        if manifest.agent_profiles.is_empty() {
            return Err("missing_step: agent_profiles".into());
        }
        if manifest.projects.is_empty() {
            return Err("missing_step: projects".into());
        }
        let defaults = Defaults::read(
            manifest.privacy,
            manifest.budget,
            manifest.provider.is_some(),
        )?;

        let own: Vec<PathBuf> = reserved.iter().flat_map(|path| locations(path)).collect();
        let file = |value: &str, field: &str| {
            let refused = || Failure::from(format!("invalid_path: {field}"));
            let path = absolute(base, value)
                .map(PathBuf::from)
                .map_err(|_| refused())?;
            // A service's own file is never read or written as a setup secret:
            // the credential goes to the draft's `base_url`.
            if matches!(
                field,
                "credential_file" | "passphrase_file" | "enrollment_token_file"
            ) && locations(&path).iter().any(|found| own.contains(found))
            {
                return Err(refused());
            }
            Ok(path)
        };
        let token_file = file(
            &manifest.owner_authentication.enrollment_token_file,
            "enrollment_token_file",
        )?;
        let vault_file = file(&manifest.vault.file, "vault_file")?;
        let passphrase_file = file(&manifest.vault.passphrase_file, "passphrase_file")?;
        let db = std::path::absolute(db)?;
        let audit_db = std::path::absolute(audit_db)?;
        let lock_file = lock_path(&db);
        separate_store_paths(
            &[
                ("db", &lock_file),
                ("enrollment_token_file", &token_file),
                ("vault_file", &vault_file),
                ("passphrase_file", &passphrase_file),
            ],
            &[("db", &db), ("audit_db", &audit_db)],
        )
        .map_err(|field| format!("invalid_path: {field}"))?;

        let passphrase = match typed {
            Some(typed) => {
                validate_secret_path(&passphrase_file)
                    .map_err(|_| "invalid_path: passphrase_file")?;
                Zeroizing::new(typed.to_string())
            }
            None => read_owner_only_passphrase_file(&passphrase_file)
                .map_err(|_| "invalid_path: passphrase_file")?,
        };
        let mut provider = manifest
            .provider
            .map(|section| Provider::read(section, &db, file))
            .transpose()?;
        if let Some(provider) = &provider {
            // Its own files beside the database, apart from every other file.
            separate_store_paths(
                &[
                    ("db", &lock_file),
                    ("enrollment_token_file", &token_file),
                    ("vault_file", &vault_file),
                    ("passphrase_file", &passphrase_file),
                    ("credential_file", &provider.credential_file),
                    ("provider route", &provider.route_file),
                ],
                &[
                    ("db", &db),
                    ("audit_db", &audit_db),
                    ("provider capability", &provider.capability_db),
                    ("provider grant", &provider.grant_store),
                ],
            )
            .map_err(|field| format!("invalid_path: {field}"))?;
        }
        let token_exists = std::fs::symlink_metadata(&token_file).is_ok();
        let token = token_exists
            .then(|| read_enrollment_token_file(&token_file))
            .transpose()
            .map_err(|_| "invalid_path: enrollment_token_file")?;
        if token_exists && !owner_only(&token_file) {
            return Err("invalid_path: enrollment_token_file".into());
        }
        // The text covers comments; the parsed values cover TOML escapes.
        let parsed = toml::Value::Table(toml::from_str(&text).map_err(|_| "invalid_manifest")?);
        let holds = |secret: &str| text.contains(secret) || any_string(&parsed, secret);
        if holds(&passphrase)
            || token.is_some_and(|t| holds(&t))
            || provider.as_ref().is_some_and(|p| holds(&p.credential))
        {
            return Err("secret_in_manifest".into());
        }
        let vault_exists = std::fs::symlink_metadata(&vault_file).is_ok();
        if vault_exists {
            check_vault(&vault_file, &passphrase)?;
        }

        let sessions = beside(&db, ".sessions");
        let provider_files = provider.iter().flat_map(|p| {
            [
                p.route_file.as_path(),
                &p.capability_db,
                &p.grant_store,
                &p.credential_file,
            ]
            .into_iter()
            .chain(p.ca_certificate_file())
        });
        let protected: Vec<PathBuf> = [
            &db,
            &audit_db,
            &sessions,
            &lock_file,
            &token_file,
            &vault_file,
            &passphrase_file,
        ]
        .into_iter()
        .map(PathBuf::as_path)
        .chain(provider_files)
        .chain(reserved.iter().map(PathBuf::as_path))
        .flat_map(locations)
        .collect();
        let stored = if db.exists() {
            Some(read_only(&db)?)
        } else {
            None
        };
        // An empty database stands in while there is none.
        let empty = Database::open(":memory:")?;
        let has_registry = stored
            .as_ref()
            .is_some_and(|d| d.schema_version().is_ok_and(|v| v >= 42));
        let (stored_profiles, stored_projects) = match stored.as_ref().filter(|_| has_registry) {
            Some(d) => (
                d.list_agent_profiles(LIST_LIMIT)?,
                d.list_projects(LIST_LIMIT)?,
            ),
            None => Default::default(),
        };
        // Also the projects this manifest does not list.
        if stored_projects.iter().any(|project| {
            let root = canonical_path(Path::new(&project.root));
            protected.iter().any(|path| paths_overlap(path, &root))
        }) {
            return Err("invalid_root".into());
        }
        let now = SystemClock.now_unix_seconds();

        let mut slugs = HashSet::new();
        let mut profiles = Vec::new();
        for draft in manifest.agent_profiles {
            let mut wanted = draft.resolve(now)?;
            if !slugs.insert(wanted.slug.to_ascii_lowercase()) {
                return Err("already_exists".into());
            }
            let found = stored_profiles
                .iter()
                .find(|p| p.slug.eq_ignore_ascii_case(&wanted.slug));
            if let Some(found) = found {
                wanted.created_at = found.created_at;
                if *found != wanted {
                    return Err(format!("setup_conflict: agent profile {}", wanted.slug).into());
                }
            }
            profiles.push((draft, wanted, found.is_some()));
        }
        let pending: Vec<String> = profiles.iter().map(|(_, p, _)| p.slug.clone()).collect();

        let mut slugs = HashSet::new();
        let mut roots: Vec<PathBuf> = Vec::new();
        let mut projects = Vec::new();
        for mut draft in manifest.projects {
            draft.root = project_root(base, &draft.root)?;
            let resolved = draft.resolve(now)?;
            if !slugs.insert(resolved.slug.to_ascii_lowercase()) {
                return Err("already_exists".into());
            }
            let found = stored_projects
                .iter()
                .find(|p| p.slug.eq_ignore_ascii_case(&resolved.slug));
            let (planned, exists) = match found {
                Some(found) => {
                    let same = found.slug == resolved.slug
                        && found.name == resolved.name
                        && found.policy_preset == resolved.policy_preset
                        && found.indexing == resolved.indexing
                        && found
                            .agent_profile
                            .eq_ignore_ascii_case(&resolved.agent_profile)
                        && std::fs::canonicalize(&draft.root)
                            .is_ok_and(|root| root == Path::new(&found.root));
                    if !same {
                        return Err(format!("setup_conflict: project {}", resolved.slug).into());
                    }
                    let planned = PlannedProject {
                        record: found.clone(),
                        adopted: false,
                    };
                    (planned, true)
                }
                None => {
                    let planned = stored
                        .as_ref()
                        .unwrap_or(&empty)
                        .plan_project_with(&draft, now, &protected, &pending)?;
                    (planned, false)
                }
            };
            let root = PathBuf::from(&planned.record.root);
            if roots.iter().any(|other| paths_overlap(other, &root))
                || protected.iter().any(|path| paths_overlap(path, &root))
            {
                return Err("invalid_root".into());
            }
            roots.push(root);
            projects.push((draft, planned, exists));
        }

        if let Some(provider) = &provider
            && !projects.iter().any(|p| p.1.record.slug == provider.project)
        {
            return Err("invalid_provider: project".into());
        }

        let mut plan = Self {
            db,
            audit_db,
            deployment_mode: manifest.deployment_mode,
            token_file,
            token_exists,
            vault_file,
            passphrase_file,
            vault_exists,
            protected,
            profiles,
            projects,
            provider: provider.take(),
            defaults,
            scoped: HashSet::new(),
        };
        if let Some(record) = &record {
            for (step, detail) in plan.details() {
                if record
                    .step(step)
                    .is_some_and(|done| !same_detail(step, &done.detail, &detail))
                {
                    return Err(format!("setup_conflict: {step}").into());
                }
            }
            // A recorded step whose file is gone is not silently redone.
            if record.step("owner_authentication").is_some() && !plan.token_exists {
                return Err("setup_invalid: owner_authentication".into());
            }
            if record.step("vault").is_some() && !plan.vault_exists {
                return Err("setup_invalid: vault".into());
            }
        }
        if let Some(stored) = &stored {
            let done = record
                .as_ref()
                .is_some_and(|r| r.step("projects").is_some());
            for (_, planned, _) in &plan.projects {
                let slug = &planned.record.slug;
                if plan.defaults.stored(stored, slug)? {
                    plan.scoped.insert(slug.clone());
                } else if done && plan.defaults.writes_rows() {
                    return Err(format!("setup_invalid: route scope {slug}").into());
                }
            }
        }
        if let Some(provider) = &mut plan.provider {
            let installation = Installation {
                vault_file: &plan.vault_file,
                passphrase_file: &plan.passphrase_file,
                audit_db: &plan.audit_db,
            };
            provider.inspect(&installation, &passphrase, plan.vault_exists)?;
            if record.is_some_and(|r| r.step("projects").is_some()) && !provider.complete() {
                return Err("setup_invalid: provider".into());
            }
        }
        Ok(plan)
    }

    /// What each step records, in step order.
    fn details(&self) -> [(&'static str, Value); 5] {
        // Sorted: reordering the manifest entries is not another value.
        let mut profiles: Vec<&str> = self.profiles.iter().map(|p| p.1.slug.as_str()).collect();
        let mut projects: Vec<&str> = self
            .projects
            .iter()
            .map(|p| p.1.record.slug.as_str())
            .collect();
        profiles.sort_unstable();
        projects.sort_unstable();
        let mut projects = json!({
            "slugs": projects,
            "privacy": self.defaults.privacy(),
            "budget": self.defaults.budget(),
            "extensions": defaults::extensions(),
        });
        if let Some(provider) = &self.provider {
            projects["provider"] = provider.detail();
        }
        [
            ("deployment_mode", json!({"mode": self.deployment_mode})),
            (
                "owner_authentication",
                json!({"method": "enrollment_token_file", "file": self.token_file}),
            ),
            (
                "vault",
                json!({
                    "file": self.vault_file,
                    "passphrase_file": self.passphrase_file,
                    "unlock_mode": "manual",
                }),
            ),
            ("agent_profiles", json!({"slugs": profiles})),
            ("projects", projects),
        ]
    }

    fn preview(&self) -> Value {
        let steps: Vec<Value> = self
            .details()
            .into_iter()
            .map(|(step, detail)| json!({"step": step, "detail": detail}))
            .collect();
        let profiles: Vec<&AgentProfile> = self
            .profiles
            .iter()
            .filter(|p| !p.2)
            .map(|p| &p.1)
            .collect();
        let projects: Vec<&PlannedProject> = self
            .projects
            .iter()
            .filter(|p| !p.2)
            .map(|p| &p.1)
            .collect();
        let mut preview = json!({
            "dry_run": true,
            "steps": steps,
            "issue_enrollment_token": !self.token_exists,
            "init_vault": !self.vault_exists,
            "create": {"agent_profiles": profiles, "projects": projects},
            "activate": true,
        });
        self.explain_route(&mut preview);
        preview
    }

    /// Why there is no provider route to run a task with.
    fn explain_route(&self, report: &mut Value) {
        if self.provider.is_none() {
            report["no_route_reason"] = json!("no_provider_section");
        }
    }

    /// The state and audit databases a write goes to.
    fn open_stores(&self) -> Result<(Database, AuditLog), Failure> {
        let audit = AuditLog::open(&self.audit_db, Arc::new(SystemClock))
            .map_err(|_| "audit database unavailable; nothing changed")?;
        let db = Database::open_migrated(&self.db, &SystemClock, &mut SystemRandom)?;
        Ok((db, audit))
    }

    /// Runs one step and records it. A recorded step only takes over what is
    /// missing of it.
    fn apply_step(
        &self,
        db: &mut Database,
        audit: &AuditLog,
        step: &'static str,
        incomplete: &mut Vec<String>,
    ) -> Result<(), Failure> {
        let detail = self
            .details()
            .into_iter()
            .find(|(name, _)| *name == step)
            .map(|(_, detail)| detail)
            .ok_or("unknown setup step")?;
        let done = db.setup_record()?.is_some_and(|r| r.step(step).is_some());
        let target = format!("setup {step}");
        if !done {
            record(audit, &target, None, "started", &detail)?;
        }
        match step {
            "owner_authentication" if !self.token_exists => {
                let token = generate_enrollment_token()?;
                write_new_enrollment_token_file(&self.token_file, &token)?;
            }
            "vault" if !self.vault_exists => self.init_vault()?,
            "agent_profiles" => {
                for (draft, plan, _) in self.profiles.iter().filter(|p| !p.2) {
                    create_profile(db, audit, draft, plan, incomplete)?;
                }
            }
            "projects" => {
                for (draft, plan, _) in self.projects.iter().filter(|p| !p.2) {
                    create_project(db, audit, draft, plan, &self.protected, incomplete)?;
                }
                for (_, plan, _) in &self.projects {
                    let slug = &plan.record.slug;
                    if !self.scoped.contains(slug) {
                        self.defaults.write(db, audit, slug, incomplete)?;
                    }
                }
                if let Some(provider) = &self.provider {
                    provider.apply(&Installation {
                        vault_file: &self.vault_file,
                        passphrase_file: &self.passphrase_file,
                        audit_db: &self.audit_db,
                    })?;
                }
            }
            _ => {}
        }
        if !done {
            db.complete_setup_step(step, &detail, SystemClock.now_unix_seconds())?;
            if record(audit, &target, None, "allowed", &detail).is_err() {
                incomplete.push(target);
            }
        }
        Ok(())
    }

    /// Every step in order, then the activation.
    fn apply_all(
        &self,
        db: &mut Database,
        audit: &AuditLog,
        incomplete: &mut Vec<String>,
    ) -> Result<(), Failure> {
        // Every recorded step is compared before the first side effect.
        if let Some(recorded) = db.setup_record()? {
            for (step, detail) in self.details() {
                if recorded
                    .step(step)
                    .is_some_and(|d| !same_detail(step, &d.detail, &detail))
                {
                    return Err(format!("setup_conflict: {step}").into());
                }
            }
        }
        for step in impkeeper_storage::setup::SETUP_STEPS {
            self.apply_step(db, audit, step, incomplete)?;
        }
        self.activate(db, audit, incomplete)
    }

    fn activate(
        &self,
        db: &mut Database,
        audit: &AuditLog,
        incomplete: &mut Vec<String>,
    ) -> Result<(), Failure> {
        let detail = json!({"record_version": impkeeper_storage::setup::SETUP_RECORD_VERSION});
        record(audit, "setup activation", None, "started", &detail)?;
        db.activate_setup(SystemClock.now_unix_seconds())?;
        if record(audit, "setup activation", None, "allowed", &detail).is_err() {
            incomplete.push("setup activation".into());
        }
        Ok(())
    }

    fn apply(&self) -> Result<Value, Failure> {
        let (mut db, audit) = self.open_stores()?;
        let mut incomplete = Vec::new();
        self.apply_all(&mut db, &audit, &mut incomplete)?;
        let recorded = db.setup_record()?;
        // Closed first, so that the doctor sees the installation at rest.
        drop((db, audit));
        // Activation is committed: findings are reported, not turned into a
        // failed run that could not be repeated.
        let doctor = doctor::closing_report(&self.db);
        let failed: Vec<&str> = doctor
            .checks
            .iter()
            .filter(|check| check.severity == doctor::Severity::Fail)
            .map(|check| check.id)
            .collect();
        if !failed.is_empty() {
            eprintln!(
                "warning: setup is activated, but doctor reports failures: {}",
                failed.join(", ")
            );
        }
        let mut report = json!({
            "dry_run": false,
            "state": "activated",
            "record": recorded,
            "doctor": doctor,
        });
        if let Some(provider) = &self.provider {
            report["provider_route"] = json!(provider.route_file);
        }
        self.explain_route(&mut report);
        if !incomplete.is_empty() {
            eprintln!(
                "warning: done, but the audit entry after the write failed: {}",
                incomplete.join(", ")
            );
            report["audit_incomplete"] = json!(incomplete);
        }
        Ok(report)
    }

    /// The `vault init` command itself, with its audit entry.
    fn init_vault(&self) -> Result<(), Failure> {
        vault_command::run(&VaultArgs {
            command: VaultCommand::Init(VaultInitArgs {
                vault_file: self.vault_file.clone(),
                passphrase_file: self.passphrase_file.clone(),
                audit_db: self.audit_db.clone(),
                actor: ACTOR.into(),
            }),
        })
        .map(|_| ())
    }
}

/// No group or other bits, owned by this user and without a second name.
fn owner_only(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        // SAFETY: geteuid has no preconditions and cannot fail.
        let user = unsafe { libc::geteuid() };
        meta.mode() & 0o077 == 0 && meta.uid() == user && meta.nlink() == 1
    })
}

fn any_string(value: &toml::Value, needle: &str) -> bool {
    match value {
        toml::Value::String(text) => text.contains(needle),
        toml::Value::Array(items) => items.iter().any(|item| any_string(item, needle)),
        toml::Value::Table(table) => table.values().any(|item| any_string(item, needle)),
        _ => false,
    }
}

/// An existing vault is taken over only when the passphrase file unlocks it and
/// it has the manual unlock mode.
fn check_vault(file: &Path, passphrase: &str) -> Result<(), Failure> {
    const REFUSED: &str = "setup_invalid: vault";
    let target = VaultPath::bind(file).map_err(|_| REFUSED)?;
    let mut vault = target.open(Arc::new(SystemClock)).map_err(|_| REFUSED)?;
    vault.unlock(passphrase.as_bytes()).map_err(|_| REFUSED)?;
    if vault.unlock_mode() != UnlockMode::Manual {
        return Err(REFUSED.into());
    }
    Ok(())
}
