//! WP05 historical ETA from completed attempts (Round 18 Q252, ADR 0184).
//! Fixture evidence only: temporary databases and an injected clock.

use std::path::{Path, PathBuf};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, WaitReason};
use impkeeper_orchestrator::{CheckpointDraft, EtaBoundDraft, EtaSource, EtaValue, Orchestrator};
use impkeeper_storage::{ClaimedTask, FinishOutcome, LeaseProof, WaitRequest};
use rusqlite::{Connection, params};

const P: &str = "project";
const NOW: i64 = 1_767_225_600;
const LEASE: u32 = 3_600;

struct Fx {
    orch: Orchestrator,
    clock: FixedClock,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let clock = FixedClock::new(NOW);
    let orch = open(&path, &clock);
    Fx {
        orch,
        clock,
        path,
        _dir: dir,
    }
}

fn open(path: &Path, clock: &FixedClock) -> Orchestrator {
    Orchestrator::open(path, clock, &mut DeterministicRandom::new(5)).expect("open")
}

impl Fx {
    fn create(&mut self, project: &str, task: &str) {
        self.orch
            .database_mut()
            .create_task(project, task, &self.clock, &Redactor::empty())
            .expect("create");
    }

    fn claim(&mut self, project: &str, task: &str) -> ClaimedTask {
        let claim = self
            .orch
            .claim_next(project, "worker", LEASE, &self.clock, &Redactor::empty())
            .unwrap()
            .expect("claim");
        assert_eq!(claim.task.task_id, task);
        claim
    }

    fn version(&self, project: &str, task: &str) -> u32 {
        self.orch
            .database()
            .get_task(project, task)
            .unwrap()
            .version
    }

    fn finish(&mut self, claim: &ClaimedTask, outcome: FinishOutcome<'_>) {
        let task = &claim.task;
        let version = self.version(&task.project_id, &task.task_id);
        self.orch
            .database_mut()
            .finish_task(
                &task.project_id,
                &task.task_id,
                version,
                LeaseProof {
                    owner: "worker",
                    lease_epoch: claim.lease.lease_epoch,
                },
                outcome,
                &self.clock,
                &Redactor::empty(),
            )
            .expect("finish");
    }

    fn completed(&mut self, project: &str, task: &str, seconds: i64) {
        self.create(project, task);
        let claim = self.claim(project, task);
        self.clock.advance(seconds);
        self.finish(&claim, FinishOutcome::Completed);
    }

    fn history(&mut self, project: &str, prefix: &str, durations: &[i64]) {
        for (index, seconds) in durations.iter().enumerate() {
            self.completed(project, &format!("{prefix}-{index}"), *seconds);
        }
    }

    fn wait(&mut self, task: &str, seconds: i64) {
        self.checkpoint(task); // resume needs one
        let version = self.version(P, task);
        self.orch
            .database_mut()
            .mark_waiting(
                &WaitRequest {
                    project_id: P,
                    task_id: task,
                    expected_version: version,
                    reason: WaitReason::Input,
                    resume_policy: ResumePolicy::Manual,
                    next_eligible_at: None,
                },
                &self.clock,
                &Redactor::empty(),
            )
            .expect("wait");
        self.clock.advance(seconds);
        let version = self.version(P, task);
        self.orch
            .resume(P, task, version, &self.clock, &Redactor::empty())
            .expect("resume");
        self.clock.advance(5_000); // queued gap
    }

    fn checkpoint(&mut self, task: &str) {
        self.orch
            .checkpoint(
                P,
                task,
                &CheckpointDraft::minimal(1, "goal", "next"),
                &self.clock,
                &Redactor::empty(),
            )
            .expect("checkpoint");
    }

    fn cancel(&mut self, task: &str) {
        let version = self.version(P, task);
        self.orch
            .cancel(P, task, version, &self.clock, &Redactor::empty())
            .expect("cancel");
    }

    /// Reads a fresh queued probe's ETA and cancels it again.
    fn probe(&mut self, task: &str) -> EtaValue {
        self.create(P, task);
        let value = self.orch.task_eta(P, task).unwrap();
        self.cancel(task);
        value
    }

    fn sql(&self) -> Connection {
        let conn = Connection::open(&self.path).unwrap();
        conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
        conn
    }

    /// Fixture injection of the workflow-run link that names a task's template.
    fn template(&self, task: &str, extension: &str) {
        let digest = "0".repeat(64);
        self.sql()
            .execute(
                "INSERT INTO extension_workflow_runs
                    (project_id, install_seq, install_scope, extension_id, version, run_key,
                     task_id, definition_digest, parameters_json, parameters_digest, plan_json,
                     max_concurrency, budget_units_total, budget_units_used, state, created_by,
                     created_at, updated_at)
                 VALUES (?1, 1, 'project', ?2, '1', ?3, ?3, ?4, '{}', ?4, '{}', 1, 1, 0,
                         'pending', 'owner', 0, 0)",
                params![P, extension, task, digest],
            )
            .unwrap();
    }
}

fn assert_historical(value: &EtaValue, median: i64, sample_size: u32) {
    assert_eq!(value.source, EtaSource::Historical, "{value:?}");
    assert_eq!(value.remaining_seconds, Some(median));
    assert_eq!(value.estimated_at, Some(value.computed_at + median));
    assert_eq!(value.sample_size, Some(sample_size));
}

fn assert_unknown(value: &EtaValue) {
    assert_eq!(value.source, EtaSource::Unknown, "{value:?}");
    assert_eq!(value.estimated_at, None);
    assert_eq!(value.earliest_at, None);
    assert_eq!(value.latest_at, None);
    assert_eq!(value.sample_size, None);
}

#[test]
fn five_samples_give_median_and_quartiles_four_give_unknown() {
    let mut fx = fx();
    fx.history(P, "done", &[500, 100, 400, 200]);
    assert_unknown(&fx.probe("probe-4"));

    fx.completed(P, "done-4", 300);
    let value = fx.probe("probe-5");
    assert_historical(&value, 300, 5);
    assert_eq!(value.earliest_at, Some(value.computed_at + 200));
    assert_eq!(value.latest_at, Some(value.computed_at + 400));
}

#[test]
fn waits_and_queued_gaps_are_excluded_from_durations_and_elapsed_time() {
    let mut fx = fx();
    for index in 0..5 {
        let task = format!("done-{index}");
        fx.create(P, &task);
        fx.clock.advance(700); // queued before the claim
        fx.claim(P, &task);
        fx.clock.advance(100);
        fx.wait(&task, 10_000);
        let claim = fx.claim(P, &task);
        fx.clock.advance(200);
        fx.finish(&claim, FinishOutcome::Completed);
    }
    fx.create(P, "current");
    fx.claim(P, "current");
    fx.clock.advance(100);
    fx.wait("current", 10_000);
    fx.claim(P, "current");
    let value = fx.orch.task_eta(P, "current").unwrap();
    assert_historical(&value, 200, 5);
}

#[test]
fn elapsed_time_reaching_the_median_is_unknown_never_zero() {
    let mut fx = fx();
    fx.history(P, "done", &[100, 200, 300, 400, 500]);
    fx.create(P, "current");
    fx.claim(P, "current");
    let started = fx.clock.now_unix_seconds();
    fx.clock.advance(100);
    fx.checkpoint("current");
    let value = fx.orch.task_eta(P, "current").unwrap();
    // The absolute estimate stays put while the task keeps working, so the
    // stored snapshot of the claim is retained.
    assert_eq!(value.source, EtaSource::Historical);
    assert_eq!(value.estimated_at, Some(started + 300));
    assert_eq!(value.earliest_at, Some(started + 200));
    assert_eq!(value.latest_at, Some(started + 400));

    fx.clock.advance(200);
    fx.checkpoint("current");
    assert_unknown(&fx.orch.task_eta(P, "current").unwrap());
}

#[test]
fn failed_cancelled_and_paused_attempts_never_count() {
    let mut fx = fx();
    fx.history(P, "done", &[100, 100, 100, 100]);

    fx.create(P, "failed");
    let claim = fx.claim(P, "failed");
    fx.clock.advance(100);
    fx.finish(&claim, FinishOutcome::Failed { reason: "boom" });

    fx.create(P, "cancelled");
    fx.claim(P, "cancelled");
    fx.clock.advance(100);
    fx.cancel("cancelled");

    fx.create(P, "paused");
    fx.claim(P, "paused");
    fx.clock.advance(100);
    let version = fx.version(P, "paused");
    fx.orch
        .pause(
            P,
            "paused",
            version,
            &CheckpointDraft::minimal(1, "goal", "next"),
            &fx.clock,
            &Redactor::empty(),
        )
        .unwrap();
    let version = fx.version(P, "paused");
    fx.orch
        .resume(P, "paused", version, &fx.clock, &Redactor::empty())
        .unwrap();
    let claim = fx.claim(P, "paused");
    fx.finish(&claim, FinishOutcome::Completed);
    assert_unknown(&fx.probe("probe-4"));

    fx.completed(P, "done-4", 100);
    assert_historical(&fx.probe("probe-5"), 100, 5);
}

#[test]
fn only_the_completing_attempt_of_a_retried_task_is_measured() {
    let mut fx = fx();
    for index in 0..5 {
        let task = format!("done-{index}");
        fx.create(P, &task);
        let claim = fx.claim(P, &task);
        fx.clock.advance(900);
        fx.finish(&claim, FinishOutcome::Failed { reason: "boom" });
        let version = fx.version(P, &task);
        fx.orch
            .retry(P, &task, version, None, &fx.clock, &Redactor::empty())
            .unwrap();
        let claim = fx.claim(P, &task);
        fx.clock.advance(100);
        fx.finish(&claim, FinishOutcome::Completed);
    }
    assert_historical(&fx.probe("probe"), 100, 5);
}

#[test]
fn projects_and_workflow_templates_are_isolated() {
    let mut fx = fx();
    fx.history("other-project", "foreign", &[100; 5]);
    assert_unknown(&fx.probe("probe-foreign"));

    for index in 0..5 {
        let task = format!("alpha-{index}");
        fx.create(P, &task);
        fx.template(&task, "wf-alpha");
        let claim = fx.claim(P, &task);
        fx.clock.advance(1_000);
        fx.finish(&claim, FinishOutcome::Completed);
    }
    fx.history(P, "plain", &[10; 4]);

    for (task, template, expected) in [
        ("probe-alpha", "wf-alpha", Some(1_000)),
        ("probe-beta", "wf-beta", None),
    ] {
        fx.create(P, task);
        fx.template(task, template);
        fx.claim(P, task);
        let value = fx.orch.task_eta(P, task).unwrap();
        match expected {
            Some(median) => assert_historical(&value, median, 5),
            None => assert_unknown(&value),
        }
        fx.cancel(task);
    }
    // A task without a template compares against the whole project.
    assert_historical(&fx.probe("probe-plain"), 1_000, 9);
}

#[test]
fn a_configured_bound_keeps_priority_even_when_it_is_exhausted() {
    let mut fx = fx();
    fx.history(P, "done", &[1_000; 5]);
    fx.create(P, "bounded");
    let bound = |seconds| EtaBoundDraft {
        project_id: P,
        task_id: "bounded",
        scope: "task",
        slot: "",
        deadline_at: None,
        time_budget_seconds: Some(seconds),
    };
    let value = fx
        .orch
        .set_eta_bound(bound(50), &fx.clock, &Redactor::empty())
        .unwrap();
    assert_eq!(value.source, EtaSource::Deadline);
    fx.claim(P, "bounded");
    fx.clock.advance(60);
    fx.checkpoint("bounded");
    assert_unknown(&fx.orch.task_eta(P, "bounded").unwrap());
    // Attempt scope never receives a historical value.
    assert_unknown(&fx.orch.attempt_eta(P, "bounded", 1).unwrap());
}

#[test]
fn unreliable_timelines_are_dropped() {
    let mut fx = fx();
    fx.history(P, "done", &[100; 5]);
    assert_historical(&fx.probe("probe-5"), 100, 5);
    // A status event stamped before its predecessor (clock skew).
    fx.sql()
        .execute(
            "UPDATE events SET created_at = created_at - 1000
             WHERE seq = (SELECT MAX(seq) FROM events
                          WHERE task_id = 'done-0' AND type = 'task_status_changed')",
            [],
        )
        .unwrap();
    assert_unknown(&fx.probe("probe-skew"));
    // A pruned timeline without its creation event.
    fx.completed(P, "done-5", 100);
    assert_historical(&fx.probe("probe-again"), 100, 5);
    fx.sql()
        .execute(
            "DELETE FROM events WHERE task_id = 'done-1' AND type = 'task_created'",
            [],
        )
        .unwrap();
    assert_unknown(&fx.probe("probe-pruned"));
    // A reclaimed stale lease hides how long the worker was really active.
    fx.create(P, "stale");
    fx.claim(P, "stale");
    fx.clock.advance(i64::from(LEASE) + 1);
    fx.orch
        .database_mut()
        .reclaim_stale_lease(P, "stale", &fx.clock, &Redactor::empty())
        .unwrap();
    let claim = fx.claim(P, "stale");
    assert_unknown(&fx.orch.task_eta(P, "stale").unwrap());
    fx.finish(&claim, FinishOutcome::Completed);
    assert_unknown(&fx.probe("probe-stale"));
}

#[test]
fn a_delayed_retry_has_no_historical_value_until_it_is_eligible() {
    let mut fx = fx();
    fx.history("p", "done", &[600, 600, 600, 600, 600]);
    fx.create("p", "probe");
    fx.claim("p", "probe");
    let version = fx.version("p", "probe");
    let later = fx.clock.now_unix_seconds() + 86_400;
    fx.orch
        .retry_later(
            "p",
            "probe",
            version,
            Some(later),
            &fx.clock,
            &Redactor::default(),
        )
        .unwrap();
    assert_unknown(&fx.orch.task_eta("p", "probe").unwrap());
}
