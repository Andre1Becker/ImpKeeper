//! The terminal form of `project new` and `profile new`. It only collects the
//! drafts; validation, creation and audit are those of the flag path.

use std::path::{Path, PathBuf};

use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_storage::db::Database;
use impkeeper_storage::registry::{
    AUTONOMY_LEVELS, AgentProfile, AgentProfileDraft, DEFAULT_AUTONOMY_LEVEL, Indexing,
    POLICY_PRESETS, PlannedProject, ProjectDraft,
};
use serde_json::{Value, json};

use super::{
    Failure, LIST_LIMIT, Target, apply_report, create_profile, create_project, existing,
    project_root, read,
};
use crate::prompt::{ask, choose, discard_input, line, require_terminal};

fn optional(question: &str) -> Result<Option<String>, Failure> {
    let answer = line(&format!("{question} (empty for none): "), false)?;
    let answer = answer.trim();
    Ok((!answer.is_empty()).then(|| answer.to_string()))
}

/// Comma-separated patterns, so a pattern with a comma needs a manifest.
fn patterns(question: &str) -> Result<Vec<String>, Failure> {
    Ok(optional(&format!("{question}, comma separated"))?
        .iter()
        .flat_map(|answer| answer.split(','))
        .map(|pattern| pattern.trim().to_string())
        .filter(|pattern| !pattern.is_empty())
        .collect())
}

pub(crate) fn indexing() -> Result<Option<Indexing>, Failure> {
    if choose("Index project knowledge", &["y", "n"], "n")? != "y" {
        return Ok(None);
    }
    Ok(Some(Indexing {
        include: patterns("Include patterns")?,
        exclude: patterns("Exclude patterns")?,
    }))
}

fn profiles(db: Option<&Database>) -> Result<Vec<AgentProfile>, Failure> {
    Ok(match db {
        Some(db) => db.list_agent_profiles(LIST_LIMIT)?,
        None => Vec::new(),
    })
}

fn pick(stored: &[AgentProfile], question: &str) -> Result<AgentProfile, Failure> {
    let slugs: Vec<&str> = stored.iter().map(|p| p.slug.as_str()).collect();
    eprintln!("Agent profiles: {}", slugs.join(", "));
    loop {
        let answer = ask(question, None)?;
        if let Some(found) = stored.iter().find(|p| p.slug.eq_ignore_ascii_case(&answer)) {
            return Ok(found.clone());
        }
        eprintln!("No such agent profile.");
    }
}

fn new_profile() -> Result<AgentProfileDraft, Failure> {
    Ok(AgentProfileDraft {
        name: ask("Agent profile name", None)?,
        slug: None,
        instructions: optional("Instructions")?,
        preferred_model: optional("Preferred model")?,
        autonomy_level: Some(choose(
            "Autonomy level",
            &AUTONOMY_LEVELS,
            DEFAULT_AUTONOMY_LEVEL,
        )?),
    })
}

/// A new profile with the settings of a stored one.
fn copied_profile(stored: &[AgentProfile]) -> Result<AgentProfileDraft, Failure> {
    let source = pick(stored, "Copy which profile")?;
    Ok(AgentProfileDraft {
        name: ask("New agent profile name", None)?,
        slug: None,
        instructions: Some(source.instructions),
        preferred_model: source.preferred_model,
        autonomy_level: Some(source.autonomy_level),
    })
}

/// Validates a new profile against the stored ones.
fn plan_profile(draft: &AgentProfileDraft, db: Option<&Database>) -> Result<AgentProfile, Failure> {
    let profile = draft.resolve(SystemClock.now_unix_seconds())?;
    if let Some(db) = db
        && db.has_agent_profile(&profile.slug)?
    {
        return Err("already_exists".into());
    }
    Ok(profile)
}

/// Shows the validated records and asks for them to be created. `None` means
/// that the dry run ends here.
fn review(target: &Target, create: &Value) -> Result<Option<Value>, Failure> {
    if target.dry_run {
        return Ok(Some(json!({"dry_run": true, "create": create})));
    }
    eprintln!("Review:\n{}", serde_json::to_string_pretty(create)?);
    discard_input();
    if choose("Create", &["y", "n"], "n")? != "y" {
        return Err("not_confirmed".into());
    }
    Ok(None)
}

pub(super) fn profile(target: &Target) -> Result<Value, Failure> {
    require_terminal()?;
    let db = existing(&target.db)?;
    let stored = profiles(db.as_ref())?;
    let copy = !stored.is_empty() && choose("Agent profile", &["new", "copy"], "new")? == "copy";
    let draft = if copy {
        copied_profile(&stored)?
    } else {
        new_profile()?
    };
    let plan = plan_profile(&draft, db.as_ref())?;
    if let Some(preview) = review(target, &json!({"agent_profiles": [&plan]}))? {
        return Ok(preview);
    }
    apply_report(target, |db, audit, incomplete| {
        let created = create_profile(db, audit, &draft, &plan, incomplete)?;
        Ok(json!({"agent_profiles": [created]}))
    })
}

pub(super) fn project(target: &Target) -> Result<Value, Failure> {
    require_terminal()?;
    let db = existing(&target.db)?;
    let stored = profiles(db.as_ref())?;
    let name = ask("Project name", None)?;
    let root = project_root(Path::new(""), &ask("Project root directory", None)?)?;
    let policy_preset = choose("Policy preset", &POLICY_PRESETS, "standard")?;
    let choice = if stored.is_empty() {
        "new".to_string()
    } else {
        choose("Agent profile", &["select", "copy", "new"], "select")?
    };
    let (agent_profile, profile) = if choice == "select" {
        (pick(&stored, "Agent profile")?.slug, None)
    } else {
        let draft = if choice == "copy" {
            copied_profile(&stored)?
        } else {
            new_profile()?
        };
        let plan = plan_profile(&draft, db.as_ref())?;
        (plan.slug.clone(), Some((draft, plan)))
    };
    let indexing = indexing()?;
    let draft = ProjectDraft {
        name,
        root,
        policy_preset,
        agent_profile,
        indexing,
        ..Default::default()
    };
    // The session store is named here: the empty planner has no database path.
    let mut sessions = std::path::absolute(&target.db)?.into_os_string();
    sessions.push(".sessions");
    let protected: [PathBuf; 3] = [target.db.clone(), target.audit_db.clone(), sessions.into()];
    let pending: Vec<String> = profile.iter().map(|(_, p)| p.slug.clone()).collect();
    // Any stored state counts, also one without a registry; an empty
    // database stands in only while there is none.
    let stored_state = target.db.exists().then(|| read(&target.db)).transpose()?;
    let empty;
    let planner = match &stored_state {
        Some(db) => db,
        None => {
            empty = Database::open(":memory:")?;
            &empty
        }
    };
    let plan: PlannedProject =
        planner.plan_project_with(&draft, SystemClock.now_unix_seconds(), &protected, &pending)?;
    let mut create = json!({"projects": [&plan]});
    if let Some((_, profile)) = &profile {
        create["agent_profiles"] = json!([profile]);
    }
    if let Some(preview) = review(target, &create)? {
        return Ok(preview);
    }
    apply_report(target, |db, audit, incomplete| {
        let mut created = json!({});
        if let Some((draft, plan)) = &profile {
            let profile = create_profile(db, audit, draft, plan, incomplete)?;
            created["agent_profiles"] = json!([profile]);
        }
        let project = create_project(db, audit, &draft, &plan, &protected, incomplete)?;
        created["projects"] = json!([project]);
        Ok(created)
    })
}
