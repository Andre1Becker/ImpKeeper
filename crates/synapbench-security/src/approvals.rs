use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use synapbench_core::clock::Clock;
use thiserror::Error;

use crate::policy::RiskTier;

/// Upper bound for a fresh reauthentication to satisfy R3/R4 approval.
pub const REAUTH_WINDOW_SECONDS: i64 = 120;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ApprovalError {
    #[error("approval not found")]
    NotFound,
    #[error("approval is not pending")]
    NotPending,
    #[error("approval is not approved")]
    NotApproved,
    #[error("approval expired")]
    Expired,
    #[error("approval invalidated by material change")]
    MaterialChange,
    #[error("approval already consumed")]
    AlreadyConsumed,
    #[error("fresh reauthentication required")]
    ReauthRequired,
    #[error("authority cannot be created from model output")]
    ModelAuthorityDenied,
    #[error("approval pending limit reached")]
    LimitReached,
}

/// Immutable scope an approval is bound to. Any material change to one of
/// these fields changes the hash and invalidates the approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalScope {
    pub project_id: String,
    pub task_id: String,
    pub tool: String,
    pub operation: String,
    pub target: String,
    pub parameters: Value,
    pub credential_scope: Vec<String>,
    pub risk: RiskTier,
}

impl ApprovalScope {
    /// Canonical SHA-256 hash over the exact operation, target and parameters.
    pub fn request_hash(&self) -> String {
        let canonical = serde_json::to_vec(self).expect("approval scope serializes");
        hex::encode(Sha256::digest(&canonical))
    }
}

/// Proof that the owner reauthenticated recently for a critical action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReauthProof {
    pub session_id: String,
    pub reauthenticated_at: i64,
    /// Only the runtime's authentication boundary constructs this.
    principal: OwnerPrincipal,
}

/// Marker for the owner principal. Its constructor is private to this crate's
/// authentication boundary, so model/tool code cannot fabricate authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerPrincipal {
    _private: (),
}

impl OwnerPrincipal {
    pub(crate) fn owner() -> Self {
        Self { _private: () }
    }
}

impl ReauthProof {
    pub fn from_authenticated_session(
        principal: &OwnerPrincipal,
        session_id: impl Into<String>,
        reauthenticated_at: i64,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            reauthenticated_at,
            principal: principal.clone(),
        }
    }

    fn is_valid(&self, now: i64) -> bool {
        let age = now.saturating_sub(self.reauthenticated_at);
        (0..=REAUTH_WINDOW_SECONDS).contains(&age)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved {
        decided_by: String,
        decided_at: i64,
        high_assurance: bool,
    },
    Denied {
        decided_at: i64,
    },
    Invalidated {
        at: i64,
        reason: String,
    },
    Consumed {
        at: i64,
    },
    Expired {
        at: i64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    pub scope: ApprovalScope,
    pub scope_hash: String,
    pub status: ApprovalStatus,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub one_time: bool,
}

/// In-memory approval store with an injected clock. Reading the inbox never
/// approves anything; only an authenticated owner decision creates consent.
pub struct ApprovalStore {
    inner: Mutex<StoreState>,
    clock: Box<dyn Clock>,
}

impl std::fmt::Debug for ApprovalStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalStore").finish_non_exhaustive()
    }
}

struct StoreState {
    approvals: HashMap<String, Approval>,
    counter: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalOutcome {
    Approved { high_assurance: bool },
    AwaitingDecision,
}

impl ApprovalStore {
    pub fn new(clock: Box<dyn Clock>) -> Self {
        Self {
            inner: Mutex::new(StoreState {
                approvals: HashMap::new(),
                counter: 0,
            }),
            clock,
        }
    }

    pub fn submit(
        &self,
        scope: ApprovalScope,
        expires_at: Option<i64>,
        one_time: bool,
    ) -> Result<String, ApprovalError> {
        let now = self.clock.now_unix_seconds();
        let mut state = self.inner.lock().expect("approval store lock");
        state.counter += 1;
        let id = format!("approval-{:06}", state.counter);
        let approval = Approval {
            id: id.clone(),
            scope_hash: scope.request_hash(),
            scope,
            status: ApprovalStatus::Pending,
            created_at: now,
            expires_at,
            one_time,
        };
        state.approvals.insert(id.clone(), approval);
        Ok(id)
    }

    /// Return the most recently created approval whose scope hash equals the
    /// presented scope hash, whatever its status, and submit a new pending
    /// request only when none exists. A later invocation for the exact same
    /// scope therefore reuses the owner's recorded decision instead of
    /// creating a duplicate request.
    pub fn resolve_or_submit(
        &self,
        scope: ApprovalScope,
        expires_at: Option<i64>,
        one_time: bool,
    ) -> Result<String, ApprovalError> {
        let now = self.clock.now_unix_seconds();
        let scope_hash = scope.request_hash();
        let mut state = self.inner.lock().expect("approval store lock");
        if let Some(existing) = state
            .approvals
            .values()
            .filter(|approval| approval.scope_hash == scope_hash)
            .max_by_key(|approval| approval_counter(&approval.id))
        {
            return Ok(existing.id.clone());
        }
        state.counter += 1;
        let id = format!("approval-{:06}", state.counter);
        let approval = Approval {
            id: id.clone(),
            scope_hash,
            scope,
            status: ApprovalStatus::Pending,
            created_at: now,
            expires_at,
            one_time,
        };
        state.approvals.insert(id.clone(), approval);
        Ok(id)
    }

    /// Submit a pending approval while reusing an existing pending record with
    /// the exact canonical scope hash, `one_time` and `expires_at` values, and
    /// bounding the number of pending records for the same `(tool, operation)`
    /// pair. Pending records at or past `expires_at` are first transitioned to
    /// `Expired`, so they are neither reused nor counted against the cap. A
    /// repeated matching request returns `(existing_snapshot, false)` instead of
    /// growing the store; once `max_pending` pending records exist for that
    /// tool and operation (globally, across projects), a new scope is refused
    /// with `ApprovalError::LimitReached`. Returns `(approval_snapshot, created)`
    /// taken under the same lock, so callers never need a second lookup.
    pub fn submit_reusing_pending(
        &self,
        scope: ApprovalScope,
        expires_at: Option<i64>,
        one_time: bool,
        max_pending: usize,
    ) -> Result<(Approval, bool), ApprovalError> {
        let now = self.clock.now_unix_seconds();
        let scope_hash = scope.request_hash();
        let mut state = self.inner.lock().expect("approval store lock");
        for approval in state.approvals.values_mut() {
            if matches!(approval.status, ApprovalStatus::Pending)
                && approval
                    .expires_at
                    .is_some_and(|expires_at| now >= expires_at)
            {
                approval.status = ApprovalStatus::Expired { at: now };
            }
        }
        if let Some(existing) = state
            .approvals
            .values()
            .filter(|approval| {
                matches!(approval.status, ApprovalStatus::Pending)
                    && approval.scope_hash == scope_hash
                    && approval.one_time == one_time
                    && approval.expires_at == expires_at
            })
            .max_by_key(|approval| approval_counter(&approval.id))
        {
            return Ok((existing.clone(), false));
        }
        let pending = state
            .approvals
            .values()
            .filter(|approval| {
                matches!(approval.status, ApprovalStatus::Pending)
                    && approval.scope.tool == scope.tool
                    && approval.scope.operation == scope.operation
            })
            .count();
        if pending >= max_pending {
            return Err(ApprovalError::LimitReached);
        }
        state.counter += 1;
        let id = format!("approval-{:06}", state.counter);
        let approval = Approval {
            id: id.clone(),
            scope_hash,
            scope,
            status: ApprovalStatus::Pending,
            created_at: now,
            expires_at,
            one_time,
        };
        state.approvals.insert(id, approval.clone());
        Ok((approval, true))
    }

    /// List pending requests for the approval inbox. This is read-only and
    /// grants no authority.
    pub fn list_pending(&self) -> Vec<Approval> {
        let state = self.inner.lock().expect("approval store lock");
        state
            .approvals
            .values()
            .filter(|a| matches!(a.status, ApprovalStatus::Pending))
            .cloned()
            .collect()
    }

    /// Record an explicit owner decision bound to the exact scope hash.
    pub fn approve(
        &self,
        id: &str,
        presented_scope: &ApprovalScope,
        decided_by: &str,
        reauth: Option<&ReauthProof>,
    ) -> Result<(), ApprovalError> {
        let now = self.clock.now_unix_seconds();
        let mut state = self.inner.lock().expect("approval store lock");
        let approval = state.approvals.get_mut(id).ok_or(ApprovalError::NotFound)?;
        // A decided approval keeps its recorded status; expiry only applies to
        // a pending request.
        if !matches!(approval.status, ApprovalStatus::Pending) {
            return Err(ApprovalError::NotPending);
        }
        if let Some(expires_at) = approval.expires_at
            && now >= expires_at
        {
            approval.status = ApprovalStatus::Expired { at: now };
            return Err(ApprovalError::Expired);
        }
        if approval.scope_hash != presented_scope.request_hash() {
            approval.status = ApprovalStatus::Invalidated {
                at: now,
                reason: "material_change_at_decision".into(),
            };
            return Err(ApprovalError::MaterialChange);
        }
        let needs_high_assurance = matches!(
            approval.scope.risk,
            RiskTier::R3Sensitive | RiskTier::R4Critical
        );
        if needs_high_assurance {
            let proof = reauth.ok_or(ApprovalError::ReauthRequired)?;
            if !proof.is_valid(now) {
                return Err(ApprovalError::ReauthRequired);
            }
        }
        approval.status = ApprovalStatus::Approved {
            decided_by: decided_by.to_string(),
            decided_at: now,
            high_assurance: needs_high_assurance,
        };
        Ok(())
    }

    /// Denies a pending approval. A pending approval past its `expires_at`
    /// becomes `Expired` and is refused instead of being denied.
    pub fn deny(&self, id: &str) -> Result<(), ApprovalError> {
        let now = self.clock.now_unix_seconds();
        let mut state = self.inner.lock().expect("approval store lock");
        let approval = state.approvals.get_mut(id).ok_or(ApprovalError::NotFound)?;
        // A decided approval keeps its recorded status; expiry only applies to
        // a pending request.
        if !matches!(approval.status, ApprovalStatus::Pending) {
            return Err(ApprovalError::NotPending);
        }
        if let Some(expires_at) = approval.expires_at
            && now >= expires_at
        {
            approval.status = ApprovalStatus::Expired { at: now };
            return Err(ApprovalError::Expired);
        }
        approval.status = ApprovalStatus::Denied { decided_at: now };
        Ok(())
    }

    /// Withdraw an approval before it is used. This unconditional form is kept
    /// for the accepted WP02 callers that explicitly invalidate a decided
    /// record; new cleanup paths must use [`Self::withdraw_pending`].
    pub fn withdraw(&self, id: &str) -> Result<(), ApprovalError> {
        let now = self.clock.now_unix_seconds();
        let mut state = self.inner.lock().expect("approval store lock");
        let approval = state.approvals.get_mut(id).ok_or(ApprovalError::NotFound)?;
        approval.status = ApprovalStatus::Invalidated {
            at: now,
            reason: "withdrawn_by_owner".into(),
        };
        Ok(())
    }

    /// Compare-and-set withdrawal for cleanup paths: only a still-`Pending`
    /// record is invalidated. An approved, denied, consumed, expired or
    /// invalidated record keeps its recorded status and returns
    /// `ApprovalError::NotPending`.
    pub fn withdraw_pending(&self, id: &str) -> Result<(), ApprovalError> {
        let now = self.clock.now_unix_seconds();
        let mut state = self.inner.lock().expect("approval store lock");
        let approval = state.approvals.get_mut(id).ok_or(ApprovalError::NotFound)?;
        if !matches!(approval.status, ApprovalStatus::Pending) {
            return Err(ApprovalError::NotPending);
        }
        approval.status = ApprovalStatus::Invalidated {
            at: now,
            reason: "withdrawn_by_owner".into(),
        };
        Ok(())
    }

    /// Timeout or ambiguous response leaves the action blocked; never assumes
    /// consent.
    pub fn resolve_timeout(&self, id: &str) -> Result<(), ApprovalError> {
        let now = self.clock.now_unix_seconds();
        let mut state = self.inner.lock().expect("approval store lock");
        let approval = state.approvals.get_mut(id).ok_or(ApprovalError::NotFound)?;
        if matches!(approval.status, ApprovalStatus::Pending) {
            approval.status = ApprovalStatus::Denied { decided_at: now };
        }
        Ok(())
    }

    /// Revalidate at execution time. A material change invalidates the
    /// approval; a one-time approval is consumed exactly once. Expiry only
    /// transitions a `Pending` or `Approved` record to `Expired`; a decided,
    /// consumed or already-invalidated record keeps its recorded status.
    pub fn revalidate(
        &self,
        id: &str,
        presented_scope: &ApprovalScope,
    ) -> Result<ApprovalOutcome, ApprovalError> {
        let now = self.clock.now_unix_seconds();
        let mut state = self.inner.lock().expect("approval store lock");
        let approval = state.approvals.get_mut(id).ok_or(ApprovalError::NotFound)?;
        if let Some(expires_at) = approval.expires_at
            && now >= expires_at
            && matches!(
                approval.status,
                ApprovalStatus::Pending | ApprovalStatus::Approved { .. }
            )
        {
            approval.status = ApprovalStatus::Expired { at: now };
            return Err(ApprovalError::Expired);
        }
        if approval.scope_hash != presented_scope.request_hash() {
            approval.status = ApprovalStatus::Invalidated {
                at: now,
                reason: "material_change".into(),
            };
            return Err(ApprovalError::MaterialChange);
        }
        match &approval.status {
            ApprovalStatus::Approved { high_assurance, .. } => {
                let high_assurance = *high_assurance;
                if approval.one_time {
                    approval.status = ApprovalStatus::Consumed { at: now };
                }
                Ok(ApprovalOutcome::Approved { high_assurance })
            }
            ApprovalStatus::Consumed { .. } => Err(ApprovalError::AlreadyConsumed),
            ApprovalStatus::Pending => Ok(ApprovalOutcome::AwaitingDecision),
            ApprovalStatus::Denied { .. } | ApprovalStatus::Invalidated { .. } => {
                Err(ApprovalError::NotApproved)
            }
            // A record already transitioned to `expired` keeps its status and
            // reports the fixed expiry error rather than a generic denial.
            ApprovalStatus::Expired { .. } => Err(ApprovalError::Expired),
        }
    }

    /// Current time of the store's injected clock (read-only).
    pub fn now_unix_seconds(&self) -> i64 {
        self.clock.now_unix_seconds()
    }

    pub fn get(&self, id: &str) -> Option<Approval> {
        let state = self.inner.lock().expect("approval store lock");
        state.approvals.get(id).cloned()
    }
}

/// Monotonic creation sequence of a store-generated approval id.
fn approval_counter(id: &str) -> u64 {
    id.strip_prefix("approval-")
        .and_then(|suffix| suffix.parse().ok())
        .unwrap_or(0)
}

/// Reject attempts to turn model/tool text into an owner principal.
pub fn reject_model_authority(actor: &str) -> Result<OwnerPrincipal, ApprovalError> {
    if actor == "owner" {
        Ok(OwnerPrincipal::owner())
    } else {
        Err(ApprovalError::ModelAuthorityDenied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use synapbench_core::clock::FixedClock;

    fn scope(risk: RiskTier) -> ApprovalScope {
        ApprovalScope {
            project_id: "project-a".into(),
            task_id: "task-1".into(),
            tool: "http".into(),
            operation: "publish".into(),
            target: "api.allowed.test:443".into(),
            parameters: json!({"method": "POST", "path": "/v1/post"}),
            credential_scope: vec!["provider-key".into()],
            risk,
        }
    }

    fn owner_reauth(now: i64) -> ReauthProof {
        let principal = OwnerPrincipal::owner();
        ReauthProof::from_authenticated_session(&principal, "session-owner", now)
    }

    struct SharedClock(Arc<FixedClock>);

    impl Clock for SharedClock {
        fn now_unix_seconds(&self) -> i64 {
            self.0.now_unix_seconds()
        }
    }

    #[test]
    fn opening_the_inbox_creates_no_grant_and_pending_is_not_consent() {
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let id = store
            .submit(scope(RiskTier::R3Sensitive), None, true)
            .unwrap();
        let pending = store.list_pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(store.get(&id).unwrap().status, ApprovalStatus::Pending);
        assert_eq!(
            store.revalidate(&id, &scope(RiskTier::R3Sensitive)),
            Ok(ApprovalOutcome::AwaitingDecision)
        );
    }

    #[test]
    fn r3_and_r4_require_fresh_reauth_and_expire() {
        let clock = Arc::new(FixedClock::new(1000));
        let store = ApprovalStore::new(Box::new(SharedClock(clock.clone())));
        let id = store
            .submit(scope(RiskTier::R4Critical), None, true)
            .unwrap();
        // No reauth proof -> denied.
        assert_eq!(
            store.approve(&id, &scope(RiskTier::R4Critical), "owner", None),
            Err(ApprovalError::ReauthRequired)
        );
        // Stale reauth -> denied.
        clock.set(5000);
        let stale = owner_reauth(1000);
        assert_eq!(
            store.approve(&id, &scope(RiskTier::R4Critical), "owner", Some(&stale)),
            Err(ApprovalError::ReauthRequired)
        );
        let fresh = owner_reauth(5000);
        store
            .approve(&id, &scope(RiskTier::R4Critical), "owner", Some(&fresh))
            .unwrap();
        assert!(matches!(
            store.revalidate(&id, &scope(RiskTier::R4Critical)),
            Ok(ApprovalOutcome::Approved {
                high_assurance: true
            })
        ));
    }

    #[test]
    fn material_change_invalidates_and_blocks() {
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let original = scope(RiskTier::R2Modify);
        let id = store.submit(original.clone(), None, true).unwrap();
        let fresh = owner_reauth(1000);
        store
            .approve(&id, &original, "owner", Some(&fresh))
            .unwrap();

        let mut mutated = original.clone();
        mutated.parameters = json!({"method": "POST", "path": "/v1/delete-all"});
        assert_eq!(
            store.revalidate(&id, &mutated),
            Err(ApprovalError::MaterialChange)
        );
        assert!(matches!(
            store.get(&id).unwrap().status,
            ApprovalStatus::Invalidated { .. }
        ));
        // Even the original scope is now denied.
        assert_eq!(
            store.revalidate(&id, &original),
            Err(ApprovalError::NotApproved)
        );
    }

    #[test]
    fn timeout_and_ambiguous_response_leave_action_blocked() {
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let s = scope(RiskTier::R2Modify);
        let id = store.submit(s.clone(), None, false).unwrap();
        store.resolve_timeout(&id).unwrap();
        assert!(matches!(
            store.get(&id).unwrap().status,
            ApprovalStatus::Denied { .. }
        ));
        assert_eq!(store.revalidate(&id, &s), Err(ApprovalError::NotApproved));
    }

    #[test]
    fn expiry_by_injected_clock_blocks_use() {
        let clock = Arc::new(FixedClock::new(1000));
        let store = ApprovalStore::new(Box::new(SharedClock(clock.clone())));
        let s = scope(RiskTier::R2Modify);
        let id = store.submit(s.clone(), Some(2000), false).unwrap();
        let fresh = owner_reauth(1000);
        store.approve(&id, &s, "owner", Some(&fresh)).unwrap();
        clock.set(2001);
        assert_eq!(store.revalidate(&id, &s), Err(ApprovalError::Expired));
    }

    #[test]
    fn one_time_approval_is_consumed_exactly_once_under_race() {
        let clock = Arc::new(FixedClock::new(1000));
        let store = Arc::new(ApprovalStore::new(Box::new(SharedClock(clock))));
        let s = scope(RiskTier::R2Modify);
        let id = store.submit(s.clone(), None, true).unwrap();
        let fresh = owner_reauth(1000);
        store.approve(&id, &s, "owner", Some(&fresh)).unwrap();

        let mut handles = Vec::new();
        for _ in 0..2 {
            let store = Arc::clone(&store);
            let id = id.clone();
            let s = s.clone();
            handles.push(std::thread::spawn(move || store.revalidate(&id, &s)));
        }
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let ok = results
            .iter()
            .filter(|r| matches!(r, Ok(ApprovalOutcome::Approved { .. })))
            .count();
        assert_eq!(ok, 1, "exactly one request may consume a one-time approval");
        let consumed = results
            .iter()
            .filter(|r| matches!(r, Err(ApprovalError::AlreadyConsumed)))
            .count();
        assert_eq!(consumed, 1);
    }

    #[test]
    fn deny_past_expiry_marks_expired_without_denying() {
        let clock = Arc::new(FixedClock::new(1000));
        let store = ApprovalStore::new(Box::new(SharedClock(clock.clone())));
        let s = scope(RiskTier::R2Modify);
        let id = store.submit(s, Some(2000), false).unwrap();
        clock.set(2001);
        assert_eq!(store.deny(&id), Err(ApprovalError::Expired));
        assert!(matches!(
            store.get(&id).unwrap().status,
            ApprovalStatus::Expired { at: 2001 }
        ));
    }

    #[test]
    fn decided_approval_past_expiry_keeps_its_status() {
        let clock = Arc::new(FixedClock::new(1000));
        let store = ApprovalStore::new(Box::new(SharedClock(clock.clone())));
        let s = scope(RiskTier::R2Modify);
        let approved = store.submit(s.clone(), Some(2000), false).unwrap();
        let fresh = owner_reauth(1000);
        store.approve(&approved, &s, "owner", Some(&fresh)).unwrap();
        let denied = store.submit(s.clone(), Some(2000), false).unwrap();
        store.deny(&denied).unwrap();
        clock.set(2001);
        // A decided approval keeps its recorded status and refuses further
        // decisions with `NotPending` instead of being overwritten as Expired.
        assert_eq!(store.deny(&approved), Err(ApprovalError::NotPending));
        assert_eq!(
            store.approve(&approved, &s, "owner", Some(&fresh)),
            Err(ApprovalError::NotPending)
        );
        assert_eq!(store.deny(&denied), Err(ApprovalError::NotPending));
        assert_eq!(
            store.approve(&denied, &s, "owner", Some(&fresh)),
            Err(ApprovalError::NotPending)
        );
        assert!(matches!(
            store.get(&approved).unwrap().status,
            ApprovalStatus::Approved { .. }
        ));
        assert!(matches!(
            store.get(&denied).unwrap().status,
            ApprovalStatus::Denied { .. }
        ));
    }

    #[test]
    fn resolve_or_submit_reuses_the_exact_scope_record_across_statuses() {
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let original = scope(RiskTier::R2Modify);
        let first = store
            .resolve_or_submit(original.clone(), None, true)
            .unwrap();
        // An identical scope reuses the pending request instead of adding one.
        assert_eq!(
            store
                .resolve_or_submit(original.clone(), None, true)
                .unwrap(),
            first
        );
        assert_eq!(store.list_pending().len(), 1);
        let fresh = owner_reauth(1000);
        store
            .approve(&first, &original, "owner", Some(&fresh))
            .unwrap();
        // An approved record is still the same record, never re-submitted.
        assert_eq!(
            store
                .resolve_or_submit(original.clone(), None, true)
                .unwrap(),
            first
        );
        assert_eq!(store.list_pending().len(), 0);
        // A material scope change gets a separate record.
        let mut changed = original.clone();
        changed.target = "api.other.test:443".into();
        let second = store
            .resolve_or_submit(changed.clone(), None, true)
            .unwrap();
        assert_ne!(second, first);
        assert_eq!(store.list_pending().len(), 1);
        // A denied record is returned as-is, never replaced by a new request.
        store.deny(&second).unwrap();
        assert_eq!(
            store.resolve_or_submit(changed, None, true).unwrap(),
            second
        );
        assert_eq!(store.list_pending().len(), 0);
        // `submit` keeps creating independent pending requests.
        let one = store.submit(original.clone(), None, true).unwrap();
        let two = store.submit(original, None, true).unwrap();
        assert_ne!(one, two);
        assert_eq!(store.list_pending().len(), 2);
    }

    #[test]
    fn resolve_or_submit_picks_the_latest_record_for_a_scope() {
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let s = scope(RiskTier::R2Modify);
        let older = store.submit(s.clone(), None, true).unwrap();
        let newer = store.submit(s.clone(), Some(5000), true).unwrap();
        // The newest record for the exact scope wins even when the older one
        // was decided or expired.
        store.deny(&older).unwrap();
        assert_eq!(
            store.resolve_or_submit(s.clone(), None, true).unwrap(),
            newer
        );
        assert_eq!(store.get(&newer).unwrap().expires_at, Some(5000));
        let mut fresh_scope = scope(RiskTier::R2Modify);
        fresh_scope.task_id = "task-2".into();
        let created = store
            .resolve_or_submit(fresh_scope.clone(), Some(6000), false)
            .unwrap();
        let record = store.get(&created).unwrap();
        assert_eq!(record.expires_at, Some(6000));
        assert!(!record.one_time);
        assert_eq!(record.scope, fresh_scope);
        // Numeric comparison keeps the latest record after six digits.
        assert!(approval_counter("approval-1000000") > approval_counter("approval-999999"));
    }

    #[test]
    fn resolve_or_submit_reuses_consumed_invalidated_and_expired_records() {
        let clock = Arc::new(FixedClock::new(1000));
        let store = ApprovalStore::new(Box::new(SharedClock(clock.clone())));
        let fresh = owner_reauth(1000);

        let original = scope(RiskTier::R2Modify);
        let consumed = store
            .resolve_or_submit(original.clone(), None, true)
            .unwrap();
        store
            .approve(&consumed, &original, "owner", Some(&fresh))
            .unwrap();
        assert!(matches!(
            store.revalidate(&consumed, &original),
            Ok(ApprovalOutcome::Approved { .. })
        ));
        assert_eq!(
            store.resolve_or_submit(original, None, true).unwrap(),
            consumed
        );
        assert!(store.list_pending().is_empty());

        let mut second = scope(RiskTier::R2Modify);
        second.task_id = "task-2".into();
        let withdrawn = store.resolve_or_submit(second.clone(), None, true).unwrap();
        store.withdraw(&withdrawn).unwrap();
        assert_eq!(
            store.resolve_or_submit(second, None, true).unwrap(),
            withdrawn
        );

        let mut third = scope(RiskTier::R2Modify);
        third.task_id = "task-3".into();
        let expired = store
            .resolve_or_submit(third.clone(), Some(2000), true)
            .unwrap();
        clock.set(2001);
        assert_eq!(
            store.approve(&expired, &third, "owner", Some(&fresh)),
            Err(ApprovalError::Expired)
        );
        assert_eq!(store.resolve_or_submit(third, None, true).unwrap(), expired);
        assert!(store.list_pending().is_empty());
    }

    #[test]
    fn submit_reusing_pending_deduplicates_and_bounds_pending_records() {
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let original = scope(RiskTier::R2Modify);
        let (first, created) = store
            .submit_reusing_pending(original.clone(), None, true, 2)
            .unwrap();
        assert!(created);
        let (reused, created) = store
            .submit_reusing_pending(original.clone(), None, true, 2)
            .unwrap();
        assert_eq!(reused.id, first.id);
        assert!(!created);
        assert_eq!(store.list_pending().len(), 1);
        let mut second = original.clone();
        second.task_id = "task-2".into();
        let (second_approval, created) =
            store.submit_reusing_pending(second, None, true, 2).unwrap();
        assert!(created);
        assert_ne!(second_approval.id, first.id);
        // A third distinct pending scope hits the cap for this tool/operation.
        let mut third = original.clone();
        third.task_id = "task-3".into();
        assert!(matches!(
            store.submit_reusing_pending(third.clone(), None, true, 2),
            Err(ApprovalError::LimitReached)
        ));
        assert_eq!(store.list_pending().len(), 2);
        // An existing matching pending scope is still reused at the cap.
        let (again, created) = store
            .submit_reusing_pending(original, None, true, 2)
            .unwrap();
        assert_eq!(again.id, first.id);
        assert!(!created);
        // A different tool/operation pair has its own pending budget.
        let mut other = third;
        other.tool = "other_tool".into();
        assert!(store.submit_reusing_pending(other, None, true, 1).is_ok());
    }

    #[test]
    fn submit_reusing_pending_requires_matching_metadata_and_expires_stale_pending() {
        let clock = Arc::new(FixedClock::new(1000));
        let store = ApprovalStore::new(Box::new(SharedClock(clock.clone())));
        let original = scope(RiskTier::R2Modify);
        // A pending record with the same scope hash but different `one_time` is
        // not reused for a one-time request.
        let not_one_time = store.submit(original.clone(), None, false).unwrap();
        let (created_one_time, created) = store
            .submit_reusing_pending(original.clone(), None, true, 4)
            .unwrap();
        assert!(created);
        assert_ne!(created_one_time.id, not_one_time);
        assert!(!store.get(&not_one_time).unwrap().one_time);
        assert!(store.get(&created_one_time.id).unwrap().one_time);

        // Different `expires_at` also prevents reuse.
        let mut expiring = original.clone();
        expiring.task_id = "task-expiring".into();
        let short = store.submit(expiring.clone(), Some(2000), true).unwrap();
        let (long_lived, created) = store
            .submit_reusing_pending(expiring.clone(), Some(5000), true, 4)
            .unwrap();
        assert!(created);
        assert_ne!(long_lived.id, short);

        // A pending record at or past expiry transitions to `Expired` and is
        // neither reused nor counted against the cap.
        let mut stale = original.clone();
        stale.tool = "stale_tool".into();
        let stale_id = store
            .submit_reusing_pending(stale.clone(), Some(1500), true, 2)
            .unwrap()
            .0
            .id;
        clock.set(1500);
        let (fresh_approval, created) = store
            .submit_reusing_pending(stale.clone(), Some(1500), true, 2)
            .unwrap();
        assert!(created);
        assert_ne!(fresh_approval.id, stale_id);
        assert!(matches!(
            store.get(&stale_id).unwrap().status,
            ApprovalStatus::Expired { at: 1500 }
        ));
        assert_eq!(
            store.list_pending().len(),
            5,
            "five non-expired pending records remain"
        );
    }

    #[test]
    fn withdraw_pending_only_invalidates_a_pending_record() {
        let store = ApprovalStore::new(Box::new(FixedClock::new(1000)));
        let s = scope(RiskTier::R2Modify);
        let fresh = owner_reauth(1000);

        // Pending -> Invalidated.
        let pending = store.submit(s.clone(), None, true).unwrap();
        store.withdraw_pending(&pending).unwrap();
        assert!(matches!(
            store.get(&pending).unwrap().status,
            ApprovalStatus::Invalidated { .. }
        ));

        // Approved keeps its status and refuses withdrawal.
        let approved = store.submit(s.clone(), None, true).unwrap();
        store.approve(&approved, &s, "owner", Some(&fresh)).unwrap();
        assert_eq!(
            store.withdraw_pending(&approved),
            Err(ApprovalError::NotPending)
        );
        assert!(matches!(
            store.get(&approved).unwrap().status,
            ApprovalStatus::Approved { .. }
        ));

        // Denied keeps its status.
        let denied = store.submit(s.clone(), None, true).unwrap();
        store.deny(&denied).unwrap();
        assert_eq!(
            store.withdraw_pending(&denied),
            Err(ApprovalError::NotPending)
        );
        assert!(matches!(
            store.get(&denied).unwrap().status,
            ApprovalStatus::Denied { .. }
        ));

        // Consumed keeps its status.
        let consumed = store.submit(s.clone(), None, true).unwrap();
        store.approve(&consumed, &s, "owner", Some(&fresh)).unwrap();
        assert!(matches!(
            store.revalidate(&consumed, &s),
            Ok(ApprovalOutcome::Approved { .. })
        ));
        assert_eq!(
            store.withdraw_pending(&consumed),
            Err(ApprovalError::NotPending)
        );
        assert!(matches!(
            store.get(&consumed).unwrap().status,
            ApprovalStatus::Consumed { .. }
        ));

        // Expired keeps its status.
        let expired = store.submit(s.clone(), Some(500), true).unwrap();
        assert_eq!(store.deny(&expired), Err(ApprovalError::Expired));
        assert!(matches!(
            store.get(&expired).unwrap().status,
            ApprovalStatus::Expired { .. }
        ));
        assert_eq!(
            store.withdraw_pending(&expired),
            Err(ApprovalError::NotPending)
        );
        assert!(matches!(
            store.get(&expired).unwrap().status,
            ApprovalStatus::Expired { .. }
        ));
        assert_eq!(
            store.withdraw_pending("approval-missing"),
            Err(ApprovalError::NotFound)
        );
    }

    #[test]
    fn withdrawn_or_decided_records_past_expiry_keep_their_status() {
        let clock = Arc::new(FixedClock::new(1000));
        let store = ApprovalStore::new(Box::new(SharedClock(clock.clone())));
        let s = scope(RiskTier::R2Modify);
        let fresh = owner_reauth(1000);

        let denied = store.submit(s.clone(), Some(2000), false).unwrap();
        store.deny(&denied).unwrap();
        let invalidated = store.submit(s.clone(), Some(2000), false).unwrap();
        store.withdraw_pending(&invalidated).unwrap();
        let consumed = store.submit(s.clone(), Some(2000), true).unwrap();
        store.approve(&consumed, &s, "owner", Some(&fresh)).unwrap();
        let expiring = store.submit(s.clone(), Some(2000), false).unwrap();
        store.approve(&expiring, &s, "owner", Some(&fresh)).unwrap();
        assert!(matches!(
            store.revalidate(&consumed, &s),
            Ok(ApprovalOutcome::Approved { .. })
        ));
        clock.set(2001);
        // Denied/invalidated/consumed stay decided even past expiry.
        assert_eq!(
            store.revalidate(&denied, &s),
            Err(ApprovalError::NotApproved)
        );
        assert_eq!(
            store.revalidate(&invalidated, &s),
            Err(ApprovalError::NotApproved)
        );
        assert_eq!(
            store.revalidate(&consumed, &s),
            Err(ApprovalError::AlreadyConsumed)
        );
        // An approved record past expiry transitions to `expired`; a second
        // revalidation keeps the fixed expiry error and the recorded status.
        assert_eq!(store.revalidate(&expiring, &s), Err(ApprovalError::Expired));
        assert!(matches!(
            store.get(&expiring).unwrap().status,
            ApprovalStatus::Expired { at: 2001 }
        ));
        assert_eq!(store.revalidate(&expiring, &s), Err(ApprovalError::Expired));
        assert!(matches!(
            store.get(&expiring).unwrap().status,
            ApprovalStatus::Expired { at: 2001 }
        ));
        assert!(matches!(
            store.get(&denied).unwrap().status,
            ApprovalStatus::Denied { .. }
        ));
        assert!(matches!(
            store.get(&invalidated).unwrap().status,
            ApprovalStatus::Invalidated { .. }
        ));
        assert!(matches!(
            store.get(&consumed).unwrap().status,
            ApprovalStatus::Consumed { .. }
        ));
    }

    #[test]
    fn model_or_tool_cannot_fabricate_owner_principal() {
        assert_eq!(
            reject_model_authority("assistant-model"),
            Err(ApprovalError::ModelAuthorityDenied)
        );
        assert!(reject_model_authority("owner").is_ok());
    }
}
