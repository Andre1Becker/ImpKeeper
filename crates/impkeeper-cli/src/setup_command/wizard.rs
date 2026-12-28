//! The terminal form of `impkeeper setup`. It only collects the values of a
//! version 1 manifest; validation and steps are those of the manifest path.
//! Recorded steps are not asked again.

use std::fs::OpenOptions;
use std::io::{IsTerminal, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use impkeeper_security::secret_input::{prompt_terminal_line, validate_passphrase_text};
use impkeeper_storage::registry::{AgentProfileDraft, POLICY_PRESETS};
use impkeeper_storage::setup::SetupRecord;
use serde_json::Value;
use toml::{Table, Value as Toml};
use zeroize::Zeroizing;

use super::{Failure, LIST_LIMIT, Plan, lock, read_only, stored_record};
use crate::registry_command::MANIFEST_VERSION;

fn line(prompt: &str, hidden: bool) -> Result<Zeroizing<String>, Failure> {
    prompt_terminal_line(libc::STDIN_FILENO, prompt, hidden)
        .map_err(|_| "terminal unreadable")?
        .ok_or_else(|| "setup_aborted".into())
}

/// The trimmed answer, or the default for an empty one. Without a default the
/// question is repeated.
fn ask(question: &str, default: Option<&str>) -> Result<String, Failure> {
    let prompt = match default {
        Some(default) => format!("{question} [{default}]: "),
        None => format!("{question}: "),
    };
    loop {
        let answer = line(&prompt, false)?;
        let answer = answer.trim();
        if !answer.is_empty() {
            return Ok(answer.to_string());
        }
        if let Some(default) = default {
            return Ok(default.to_string());
        }
    }
}

fn choose(question: &str, choices: &[&str], default: &str) -> Result<String, Failure> {
    let question = format!("{question} ({})", choices.join("/"));
    loop {
        let answer = ask(&question, Some(default))?;
        if choices.contains(&answer.as_str()) {
            return Ok(answer);
        }
        eprintln!("Please answer one of: {}", choices.join(", "));
    }
}

fn new_passphrase() -> Result<Zeroizing<String>, Failure> {
    loop {
        let first = line("New vault passphrase (not shown): ", true)?;
        if validate_passphrase_text(&first) != Some(first.as_str()) {
            eprintln!("Use 1 to 512 bytes without control characters.");
        } else if *first == *line("Repeat the passphrase: ", true)? {
            return Ok(first);
        } else {
            eprintln!("The two entries differ.");
        }
    }
}

/// Never replaces a file.
fn write_passphrase(path: &Path, passphrase: &str) -> Result<(), Failure> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .and_then(|mut file| {
            file.write_all(passphrase.as_bytes())
                .and_then(|()| file.sync_all())
                // A partial file would later count as the passphrase.
                .inspect_err(|_| drop(std::fs::remove_file(path)))
        })
        .map_err(|_| "invalid_path: passphrase_file".into())
}

/// A string value of a recorded step.
fn recorded(record: Option<&SetupRecord>, step: &str, key: &str) -> Option<String> {
    let detail = &record?.step(step)?.detail;
    detail.get(key)?.as_str().map(str::to_string)
}

fn recorded_slugs(record: Option<&SetupRecord>, step: &str) -> Option<Vec<String>> {
    let slugs = record?.step(step)?.detail.get("slugs")?.as_array()?;
    Some(
        slugs
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

fn table<const N: usize>(entries: [(&str, &str); N]) -> Table {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), Toml::String(value.to_string())))
        .collect()
}

/// The manifest sections of the recorded agent profiles, from the registry.
fn stored_profiles(db: &Path, slugs: &[String]) -> Result<Vec<Toml>, Failure> {
    let profiles = read_only(db)?.list_agent_profiles(LIST_LIMIT)?;
    slugs
        .iter()
        .map(|slug| {
            let profile = profiles
                .iter()
                .find(|p| &p.slug == slug)
                .ok_or("setup_invalid: agent_profiles")?;
            let mut entry = table([
                ("name", &profile.name),
                ("slug", &profile.slug),
                ("instructions", &profile.instructions),
                ("autonomy_level", &profile.autonomy_level),
            ]);
            if let Some(model) = &profile.preferred_model {
                entry.insert("preferred_model".into(), Toml::String(model.clone()));
            }
            Ok(Toml::Table(entry))
        })
        .collect()
}

fn stored_projects(db: &Path, slugs: &[String]) -> Result<Vec<Toml>, Failure> {
    let projects = read_only(db)?.list_projects(LIST_LIMIT)?;
    slugs
        .iter()
        .map(|slug| {
            let project = projects
                .iter()
                .find(|p| &p.slug == slug)
                .ok_or("setup_invalid: projects")?;
            Ok(Toml::Table(table([
                ("name", &project.name),
                ("slug", &project.slug),
                ("root", &project.root),
                ("policy_preset", &project.policy_preset),
                ("agent_profile", &project.agent_profile),
            ])))
        })
        .collect()
}

pub(super) fn run(db: &Path, audit_db: &Path, dry_run: bool) -> Result<Value, Failure> {
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Err("terminal_required: use --manifest without a terminal".into());
    }
    let record = stored_record(db)?;
    let record = record.as_ref();
    if record.is_some_and(|r| r.activated_at.is_some()) {
        return Err("already_activated".into());
    }
    eprintln!("ImpKeeper setup. Nothing is written before you confirm the review.");
    let base = std::env::current_dir()?;
    let directory = std::path::absolute(db)?;
    let directory = directory.parent().unwrap_or(Path::new("/")).to_path_buf();
    let beside = |name: &str| directory.join(name).to_string_lossy().into_owned();
    let path = |question: &str, name: &str| ask(question, Some(&beside(name)));

    let mode = match recorded(record, "deployment_mode", "mode") {
        Some(mode) => mode,
        None => choose("Deployment mode", &["local", "headless"], "local")?,
    };
    let token = match recorded(record, "owner_authentication", "file") {
        Some(file) => file,
        None => path("Owner enrollment token file", "owner.token")?,
    };
    let (vault, passphrase_file) = match (
        recorded(record, "vault", "file"),
        recorded(record, "vault", "passphrase_file"),
    ) {
        (Some(vault), Some(file)) => (vault, file),
        _ => (
            path("Vault file", "vault.bin")?,
            path("Vault passphrase file", "vault.pass")?,
        ),
    };
    let passphrase_file = base.join(passphrase_file);
    let missing = std::fs::symlink_metadata(&passphrase_file).is_err();
    if missing && record.is_some_and(|r| r.step("vault").is_some()) {
        return Err("setup_invalid: vault".into());
    }
    let typed = missing.then(new_passphrase).transpose()?;

    let profiles = match recorded_slugs(record, "agent_profiles") {
        Some(slugs) => stored_profiles(db, &slugs)?,
        None => vec![Toml::Table(table([(
            "name",
            &ask("Agent profile name", Some("Default"))?,
        )]))],
    };
    let projects = match recorded_slugs(record, "projects") {
        Some(slugs) => stored_projects(db, &slugs)?,
        None => {
            let name = ask("Project name", None)?;
            let root = ask("Project root directory", None)?;
            let preset = choose("Policy preset", &POLICY_PRESETS, "standard")?;
            let first = profiles
                .first()
                .and_then(|p| p.get("slug").or_else(|| p.get("name")))
                .and_then(Toml::as_str)
                .ok_or("missing_step: agent_profiles")?;
            // A new profile has no slug yet: resolve it as the registry does.
            let profile = AgentProfileDraft {
                name: first.to_string(),
                ..Default::default()
            }
            .resolve(0)?
            .slug;
            vec![Toml::Table(table([
                ("name", &name),
                ("root", &root),
                ("policy_preset", &preset),
                ("agent_profile", &profile),
            ]))]
        }
    };

    let mut manifest = Table::new();
    manifest.insert("version".into(), Toml::Integer(MANIFEST_VERSION.into()));
    manifest.insert("deployment_mode".into(), Toml::String(mode));
    manifest.insert("activate".into(), Toml::Boolean(true));
    manifest.insert(
        "owner_authentication".into(),
        Toml::Table(table([("enrollment_token_file", &token)])),
    );
    let passphrase_text = passphrase_file.to_str().ok_or("invalid_path")?;
    manifest.insert(
        "vault".into(),
        Toml::Table(table([
            ("file", vault.as_str()),
            ("passphrase_file", passphrase_text),
            ("unlock_mode", "manual"),
        ])),
    );
    manifest.insert("agent_profiles".into(), Toml::Array(profiles));
    manifest.insert("projects".into(), Toml::Array(projects));
    let manifest = toml::to_string(&manifest)?;
    let plan =
        |typed: Option<&str>| Plan::validate(|| Ok(manifest.clone()), &base, db, audit_db, typed);

    let preview = plan(typed.as_ref().map(|t| t.as_str()))?.preview();
    if dry_run {
        return Ok(preview);
    }
    eprintln!("Review:\n{}", serde_json::to_string_pretty(&preview)?);
    if typed.is_some() {
        eprintln!(
            "A new passphrase file is created: {}",
            passphrase_file.display()
        );
    }
    // Lines pasted earlier must not answer the confirmation.
    // SAFETY: only discards unread terminal input.
    unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) };
    if choose("Apply and activate", &["y", "n"], "n")? != "y" {
        return Err("activation_not_confirmed".into());
    }
    let database: PathBuf = std::path::absolute(db)?;
    let _lock = lock(&database)?;
    if let Some(typed) = &typed {
        // Another run may have changed the state while this one waited.
        plan(Some(typed.as_str()))?;
        write_passphrase(&passphrase_file, typed)?;
    }
    plan(None)?.apply()
}
