//! Core contracts and primitives for the ImpKeeper foundation.
//!
//! These types are versioned public contracts for storage, API and telemetry
//! work. They intentionally contain no provider-specific behaviour and make no
//! network calls.

pub mod activity_achievements;
pub mod adaptive_routing;
pub mod citation;
pub mod clock;
pub mod cursor;
pub mod event;
pub mod ids;
pub mod impact;
pub mod live;
pub mod performance_registry;
pub mod quota;
pub mod redaction;
pub mod resource;
pub mod task;
pub mod telemetry;

/// Version of the stored event envelope and payload contract.
pub const EVENT_SCHEMA_VERSION: u32 = 1;
/// Version of the SQLite schema owned by the storage crate.
pub const DB_SCHEMA_VERSION: u32 = 51;
/// Version of the WP05 orchestrator lifecycle, queue, lease, checkpoint,
/// steering, delegation join, evidence, conflict, loop-detection,
/// trigger/scheduling, emergency-stop, session-handover, ETA, quota-wait,
/// context-engine, checkpoint drift/stagnation, named-resource lease and
/// per-task impact-budget and result-arbitration contract.
pub const ORCHESTRATOR_CONTRACT_VERSION: u32 = 62;
/// Shared fixed per-attempt token budget of the runner tool loop (sum of
/// reported provider usage; unreported usage counts zero). Mirrored by
/// `impkeeper_runtime::MAX_TOOL_LOOP_TOKENS` and the handover snapshot builder.
pub const TOOL_LOOP_TOKEN_BUDGET: u64 = 16_384;
/// Shared fixed per-attempt cost budget of the runner tool loop in micro-units
/// of the reported provider cost estimate (unreported cost counts zero).
pub const TOOL_LOOP_COST_BUDGET_MICROS: u64 = 50_000;
/// Version of the WP07 context-engine contract.
pub const CONTEXT_ENGINE_CONTRACT_VERSION: u32 = 7;
/// Version of the WP08 project knowledge and memory contract.
pub const KNOWLEDGE_CONTRACT_VERSION: u32 = 7;
/// Version of the WP09 extension manifest, registry, lockfile and scoped
/// lazy activation contract.
pub const EXTENSION_CONTRACT_VERSION: u32 = 7;
/// Version of the provider-neutral session rotation, provider-change and
/// failover handover contract.
pub const SESSION_HANDOVER_CONTRACT_VERSION: u32 = 1;
/// Version of the source-labelled ETA value and display contract.
pub const ETA_CONTRACT_VERSION: u32 = 2;
/// Version of the WP06 quota ledger and controlled-failover contract.
pub const QUOTA_FAILOVER_CONTRACT_VERSION: u32 = 9;
/// Version of the WP17 activity office projection and app-wide achievements contract.
pub const ACTIVITY_ACHIEVEMENTS_CONTRACT_VERSION: u32 = 1;
/// Version of the live-smoke policy, ledger and record contract.
pub const LIVE_SMOKE_CONTRACT_VERSION: u32 = 8;
/// Version of the read-only installation doctor report contract (Round 23).
pub const DOCTOR_CONTRACT_VERSION: u32 = 1;
/// Version of the WP10 derived task trace, labelled usage report, redacted
/// export, CLI/retention and configurable retention policy contract (Round 10
/// Q190).
pub const TELEMETRY_CONTRACT_VERSION: u32 = 9;
/// Version of the WP11 adaptive routing recommendation, empirical ranking,
/// escalation, matched-comparison and per-task advisory recommendation
/// contract (beta D9 rule baseline, D10 empirical ranking and escalation, D11
/// per-task advisory recommendation).
pub const ADAPTIVE_ROUTING_CONTRACT_VERSION: u32 = 3;

/// Maximum number of criterion positions in a verified delegation receipt set.
pub const MAX_DELEGATION_RECEIPTS: usize = 16;
/// Version of the external REST/JSON API contract.
pub const API_SCHEMA_VERSION: u32 = 1;
/// Version prefix for signed replay cursors.
pub const CURSOR_VERSION: u8 = 1;
