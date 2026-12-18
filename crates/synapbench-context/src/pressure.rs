//! Dynamic context budget allocation, pressure stages, semantic-compression
//! request counting and rotation decisions (Round 6 Q80-Q83, Q94; Round 12
//! Q207). Pure and deterministic from its inputs; no wall-clock read, no
//! provider/model call and no external processing for local-only content.

use serde::{Deserialize, Serialize};

use crate::ContextError;

/// Fixed soft shares of total capacity. The generation/working reserve is
/// excluded once when computing usable input capacity; the remaining six
/// shares sum to 80 % of total capacity (100 % of usable input).
pub const SOFT_SHARE_PERCENT: [u64; 7] = [10, 10, 15, 25, 10, 10, 20];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextShareKind {
    ProtectedInstructions,
    ProjectKnowledge,
    TaskStateAndDecisions,
    CodeAndDocuments,
    RecentConversation,
    ToolResults,
    GenerationReserve,
}

pub const SHARE_KINDS: [ContextShareKind; 7] = [
    ContextShareKind::ProtectedInstructions,
    ContextShareKind::ProjectKnowledge,
    ContextShareKind::TaskStateAndDecisions,
    ContextShareKind::CodeAndDocuments,
    ContextShareKind::RecentConversation,
    ContextShareKind::ToolResults,
    ContextShareKind::GenerationReserve,
];

impl ContextShareKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProtectedInstructions => "protected_instructions",
            Self::ProjectKnowledge => "project_knowledge",
            Self::TaskStateAndDecisions => "task_state_and_decisions",
            Self::CodeAndDocuments => "code_and_documents",
            Self::RecentConversation => "recent_conversation",
            Self::ToolResults => "tool_results",
            Self::GenerationReserve => "generation_reserve",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        SHARE_KINDS.into_iter().find(|kind| kind.as_str() == value)
    }

    pub fn share_percent(self) -> u64 {
        let index = SHARE_KINDS
            .iter()
            .position(|kind| *kind == self)
            .unwrap_or(SHARE_KINDS.len() - 1);
        SOFT_SHARE_PERCENT[index]
    }

    pub fn is_reserve(self) -> bool {
        self == Self::GenerationReserve
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PressureStage {
    NormalOperation,
    IncreaseSelectiveRetrieval,
    StrengthenDeterministicFiltering,
    EvaluateCompression,
    PrepareCheckpointAndRotation,
    PreferRotation,
    BlockUnsafeGrowth,
}

impl PressureStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NormalOperation => "normal_operation",
            Self::IncreaseSelectiveRetrieval => "increase_selective_retrieval",
            Self::StrengthenDeterministicFiltering => "strengthen_deterministic_filtering",
            Self::EvaluateCompression => "evaluate_compression",
            Self::PrepareCheckpointAndRotation => "prepare_checkpoint_and_rotation",
            Self::PreferRotation => "prefer_rotation",
            Self::BlockUnsafeGrowth => "block_unsafe_growth",
        }
    }
}

/// Round 6 pressure thresholds over usable input occupancy (floor percent):
/// below 40 normal, 40-54 selective retrieval, 55-64 deterministic filtering,
/// 65-74 evaluate compression, 75-84 prepare checkpoint/rotation, 85-94
/// prefer rotation, 95 or more block unsafe context growth.
pub fn pressure_stage(pressure_percent: u64) -> PressureStage {
    match pressure_percent {
        0..=39 => PressureStage::NormalOperation,
        40..=54 => PressureStage::IncreaseSelectiveRetrieval,
        55..=64 => PressureStage::StrengthenDeterministicFiltering,
        65..=74 => PressureStage::EvaluateCompression,
        75..=84 => PressureStage::PrepareCheckpointAndRotation,
        85..=94 => PressureStage::PreferRotation,
        _ => PressureStage::BlockUnsafeGrowth,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocationRequest {
    pub kind: ContextShareKind,
    pub requested_tokens: u64,
    pub protected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocationInput {
    pub total_capacity_tokens: u64,
    pub reserved_tokens: u64,
    pub requests: Vec<AllocationRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AllocationLine {
    pub kind: ContextShareKind,
    pub soft_share_tokens: u64,
    pub requested_tokens: u64,
    pub allocated_tokens: u64,
    pub protected: bool,
    pub reassigned_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Allocation {
    pub total_capacity_tokens: u64,
    pub reserved_tokens: u64,
    pub usable_tokens: u64,
    pub occupied_tokens: u64,
    pub pressure_percent: u64,
    pub stage: PressureStage,
    pub unsafe_growth_blocked: bool,
    pub lines: Vec<AllocationLine>,
}

/// Allocates usable input capacity after reservations. Protected content is
/// allocated at its requested size and never capped by its suggested share;
/// if protected content alone exceeds usable capacity the call fails closed
/// with `protected_context_overflow` instead of truncating it. Unused soft
/// shares are reassigned to remaining requests in fixed share-kind order.
pub fn allocate_context(input: &AllocationInput) -> Result<Allocation, ContextError> {
    if input.total_capacity_tokens == 0 || input.reserved_tokens >= input.total_capacity_tokens {
        return Err(ContextError::Rule("context_capacity"));
    }
    let usable = input.total_capacity_tokens - input.reserved_tokens;
    let mut protected_total: u64 = 0;
    for (position, request) in input.requests.iter().enumerate() {
        if request.kind.is_reserve() {
            return Err(ContextError::Rule("context_allocation"));
        }
        if input.requests[..position]
            .iter()
            .any(|earlier| earlier.kind == request.kind)
        {
            return Err(ContextError::Rule("context_allocation"));
        }
        if request.protected {
            protected_total = protected_total
                .checked_add(request.requested_tokens)
                .ok_or(ContextError::Rule("context_capacity"))?;
        }
    }
    if protected_total > usable {
        return Err(ContextError::Rule("protected_context_overflow"));
    }
    let mut lines: Vec<AllocationLine> = input
        .requests
        .iter()
        .map(|request| {
            let share = (u128::from(usable) * u128::from(request.kind.share_percent()) / 80) as u64;
            AllocationLine {
                kind: request.kind,
                soft_share_tokens: share,
                requested_tokens: request.requested_tokens,
                allocated_tokens: if request.protected {
                    request.requested_tokens
                } else {
                    0
                },
                protected: request.protected,
                reassigned_tokens: 0,
            }
        })
        .collect();
    // Protected content is allocated uncapped first; non-protected base
    // allocations are capped by the capacity left after protected content and
    // granted in fixed share-kind order regardless of caller request order.
    let mut remaining = usable - protected_total;
    for kind in SHARE_KINDS {
        if kind.is_reserve() {
            continue;
        }
        let Some(line) = lines
            .iter_mut()
            .find(|line| line.kind == kind && !line.protected)
        else {
            continue;
        };
        let base = line
            .requested_tokens
            .min(line.soft_share_tokens)
            .min(remaining);
        line.allocated_tokens = base;
        remaining -= base;
    }
    // Unused capacity is reassigned to unmet non-protected requests in the
    // same fixed share-kind order.
    for kind in SHARE_KINDS {
        if kind.is_reserve() {
            continue;
        }
        let Some(line) = lines
            .iter_mut()
            .find(|line| line.kind == kind && !line.protected)
        else {
            continue;
        };
        let unmet = line.requested_tokens.saturating_sub(line.allocated_tokens);
        let extra = unmet.min(remaining);
        line.allocated_tokens += extra;
        line.reassigned_tokens = extra;
        remaining -= extra;
    }
    let occupied: u64 = lines.iter().map(|line| line.allocated_tokens).sum();
    if occupied > usable {
        return Err(ContextError::Rule("context_capacity"));
    }
    let pressure_percent = ((u128::from(occupied) * 100) / u128::from(usable)) as u64;
    let stage = pressure_stage(pressure_percent);
    Ok(Allocation {
        total_capacity_tokens: input.total_capacity_tokens,
        reserved_tokens: input.reserved_tokens,
        usable_tokens: usable,
        occupied_tokens: occupied,
        pressure_percent,
        stage,
        unsafe_growth_blocked: stage == PressureStage::BlockUnsafeGrowth,
        lines,
    })
}

/// Rotation occurs on the fourth semantic compression request (Round 6 Q83):
/// the first three requests are allowed, a request when three are already
/// recorded returns a rotation decision instead of performing compression.
pub const MAX_COMPRESSION_REQUESTS_BEFORE_ROTATION: u32 = 3;
pub const MAX_CONTEXT_RESOURCE_TOKENS: u64 = 1_000_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RotationReason {
    FourthCompressionRequest,
    PersistentPressure,
    MissedInstructions,
    Rediscovery,
    QualityLoss,
    UnsuitableModel,
    ProviderChange,
    ShiftInWork,
    Manual,
}

impl RotationReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FourthCompressionRequest => "fourth_compression_request",
            Self::PersistentPressure => "persistent_pressure",
            Self::MissedInstructions => "missed_instructions",
            Self::Rediscovery => "rediscovery",
            Self::QualityLoss => "quality_loss",
            Self::UnsuitableModel => "unsuitable_model",
            Self::ProviderChange => "provider_change",
            Self::ShiftInWork => "shift_in_work",
            Self::Manual => "manual",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "fourth_compression_request" => Self::FourthCompressionRequest,
            "persistent_pressure" => Self::PersistentPressure,
            "missed_instructions" => Self::MissedInstructions,
            "rediscovery" => Self::Rediscovery,
            "quality_loss" => Self::QualityLoss,
            "unsuitable_model" => Self::UnsuitableModel,
            "provider_change" => Self::ProviderChange,
            "shift_in_work" => Self::ShiftInWork,
            "manual" => Self::Manual,
            _ => return None,
        })
    }

    /// The fourth-request reason is produced only by the counter path; a
    /// caller cannot declare it manually.
    pub fn is_caller_supplied(self) -> bool {
        self != Self::FourthCompressionRequest
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CompressionDecision {
    Allowed {
        requests_used: u32,
        remaining_before_rotation: u32,
    },
    RotationRequired {
        requests_used: u32,
        reason: RotationReason,
    },
}

pub fn evaluate_compression_request(
    previous_requests: u32,
) -> Result<CompressionDecision, ContextError> {
    if previous_requests > MAX_COMPRESSION_REQUESTS_BEFORE_ROTATION {
        return Err(ContextError::Rule("context_compression_state"));
    }
    if previous_requests == MAX_COMPRESSION_REQUESTS_BEFORE_ROTATION {
        return Ok(CompressionDecision::RotationRequired {
            requests_used: previous_requests + 1,
            reason: RotationReason::FourthCompressionRequest,
        });
    }
    let requests_used = previous_requests + 1;
    Ok(CompressionDecision::Allowed {
        requests_used,
        remaining_before_rotation: MAX_COMPRESSION_REQUESTS_BEFORE_ROTATION - requests_used,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalProcessingKind {
    Compression,
    Embedding,
    Ranking,
}

impl ExternalProcessingKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compression => "compression",
            Self::Embedding => "embedding",
            Self::Ranking => "ranking",
        }
    }
}

/// Local-only projects make zero external compression, embedding or ranking
/// requests; the gate fails closed with `local_only_external_blocked`.
pub fn authorize_external_processing(
    local_only_project: bool,
    _kind: ExternalProcessingKind,
) -> Result<(), ContextError> {
    if local_only_project {
        Err(ContextError::Rule("local_only_external_blocked"))
    } else {
        Ok(())
    }
}

/// Compression gate combining the local-only rule and a resolved profile's
/// `allow_external_processing` setting; a profile that forbids external
/// processing fails closed with `profile_external_processing_blocked`.
pub fn authorize_compression_external(
    local_only_project: bool,
    profile_allow_external_processing: bool,
    kind: ExternalProcessingKind,
) -> Result<(), ContextError> {
    authorize_external_processing(local_only_project, kind)?;
    if !profile_allow_external_processing {
        return Err(ContextError::Rule("profile_external_processing_blocked"));
    }
    Ok(())
}

/// Host-supplied resource impact of one rotation, labelled as estimated by
/// the persistence layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotationResource {
    pub tokens_before: u64,
    pub tokens_after: u64,
}

impl RotationResource {
    pub fn validate(&self) -> Result<(), ContextError> {
        if self.tokens_before > MAX_CONTEXT_RESOURCE_TOKENS
            || self.tokens_after > MAX_CONTEXT_RESOURCE_TOKENS
        {
            return Err(ContextError::Rule("context_rotation"));
        }
        Ok(())
    }

    pub fn released_tokens(&self) -> u64 {
        self.tokens_before.saturating_sub(self.tokens_after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(kind: ContextShareKind, requested: u64, protected: bool) -> AllocationRequest {
        AllocationRequest {
            kind,
            requested_tokens: requested,
            protected,
        }
    }

    #[test]
    fn thresholds_follow_round_six_boundaries() {
        assert_eq!(pressure_stage(0), PressureStage::NormalOperation);
        assert_eq!(pressure_stage(39), PressureStage::NormalOperation);
        assert_eq!(
            pressure_stage(40),
            PressureStage::IncreaseSelectiveRetrieval
        );
        assert_eq!(
            pressure_stage(54),
            PressureStage::IncreaseSelectiveRetrieval
        );
        assert_eq!(
            pressure_stage(55),
            PressureStage::StrengthenDeterministicFiltering
        );
        assert_eq!(
            pressure_stage(64),
            PressureStage::StrengthenDeterministicFiltering
        );
        assert_eq!(pressure_stage(65), PressureStage::EvaluateCompression);
        assert_eq!(pressure_stage(74), PressureStage::EvaluateCompression);
        assert_eq!(
            pressure_stage(75),
            PressureStage::PrepareCheckpointAndRotation
        );
        assert_eq!(
            pressure_stage(84),
            PressureStage::PrepareCheckpointAndRotation
        );
        assert_eq!(pressure_stage(85), PressureStage::PreferRotation);
        assert_eq!(pressure_stage(94), PressureStage::PreferRotation);
        assert_eq!(pressure_stage(95), PressureStage::BlockUnsafeGrowth);
        assert_eq!(pressure_stage(100), PressureStage::BlockUnsafeGrowth);
    }

    #[test]
    fn allocation_reassigns_unused_shares_and_keeps_protected_uncapped() {
        let input = AllocationInput {
            total_capacity_tokens: 1_000,
            reserved_tokens: 200,
            requests: vec![
                request(ContextShareKind::ProtectedInstructions, 250, true),
                request(ContextShareKind::ProjectKnowledge, 500, false),
                request(ContextShareKind::CodeAndDocuments, 400, false),
            ],
        };
        let allocation = allocate_context(&input).expect("allocation");
        assert_eq!(allocation.usable_tokens, 800);
        let protected = &allocation.lines[0];
        assert_eq!(protected.allocated_tokens, 250);
        assert_eq!(protected.soft_share_tokens, 100);
        let knowledge = &allocation.lines[1];
        assert_eq!(knowledge.allocated_tokens, 300);
        assert!(knowledge.reassigned_tokens > 0);
        let code = &allocation.lines[2];
        assert_eq!(code.allocated_tokens, 250);
        assert_eq!(allocation.occupied_tokens, 800);
        assert_eq!(allocation.pressure_percent, 100);
        assert!(allocation.unsafe_growth_blocked);
    }

    #[test]
    fn protected_overflow_fails_closed_without_truncation() {
        let input = AllocationInput {
            total_capacity_tokens: 1_000,
            reserved_tokens: 200,
            requests: vec![
                request(ContextShareKind::ProtectedInstructions, 801, true),
                request(ContextShareKind::ToolResults, 10, false),
            ],
        };
        let error = allocate_context(&input).expect_err("must fail closed");
        assert_eq!(error.label(), "protected_context_overflow");
    }

    #[test]
    fn allocation_validates_capacity_reserve_and_kinds() {
        let zero = AllocationInput {
            total_capacity_tokens: 0,
            reserved_tokens: 0,
            requests: vec![],
        };
        assert_eq!(
            allocate_context(&zero).expect_err("zero").label(),
            "context_capacity"
        );
        let reserve = AllocationInput {
            total_capacity_tokens: 100,
            reserved_tokens: 20,
            requests: vec![request(ContextShareKind::GenerationReserve, 10, false)],
        };
        assert_eq!(
            allocate_context(&reserve).expect_err("reserve").label(),
            "context_allocation"
        );
    }

    #[test]
    fn fourth_compression_request_rotates_instead_of_compressing() {
        assert_eq!(
            evaluate_compression_request(0).expect("allowed"),
            CompressionDecision::Allowed {
                requests_used: 1,
                remaining_before_rotation: 2
            }
        );
        assert_eq!(
            evaluate_compression_request(2).expect("allowed"),
            CompressionDecision::Allowed {
                requests_used: 3,
                remaining_before_rotation: 0
            }
        );
        assert_eq!(
            evaluate_compression_request(3).expect("rotation"),
            CompressionDecision::RotationRequired {
                requests_used: 4,
                reason: RotationReason::FourthCompressionRequest
            }
        );
        assert_eq!(
            evaluate_compression_request(4)
                .expect_err("corrupt state")
                .label(),
            "context_compression_state"
        );
        assert!(!RotationReason::FourthCompressionRequest.is_caller_supplied());
        assert!(RotationReason::Manual.is_caller_supplied());
    }

    #[test]
    fn local_only_content_blocks_every_external_processing_kind() {
        for kind in [
            ExternalProcessingKind::Compression,
            ExternalProcessingKind::Embedding,
            ExternalProcessingKind::Ranking,
        ] {
            assert_eq!(
                authorize_external_processing(true, kind)
                    .expect_err("blocked")
                    .label(),
                "local_only_external_blocked"
            );
            authorize_external_processing(false, kind).expect("allowed outside local-only");
        }
    }

    #[test]
    fn allocation_reassignment_uses_fixed_share_kind_order_and_never_exceeds_usable() {
        let out_of_order = AllocationInput {
            total_capacity_tokens: 1_000,
            reserved_tokens: 200,
            requests: vec![
                request(ContextShareKind::CodeAndDocuments, 400, false),
                request(ContextShareKind::ProjectKnowledge, 500, false),
                request(ContextShareKind::ProtectedInstructions, 250, true),
            ],
        };
        let allocation = allocate_context(&out_of_order).expect("allocation");
        let knowledge = allocation
            .lines
            .iter()
            .find(|line| line.kind == ContextShareKind::ProjectKnowledge)
            .unwrap();
        let code = allocation
            .lines
            .iter()
            .find(|line| line.kind == ContextShareKind::CodeAndDocuments)
            .unwrap();
        assert_eq!(knowledge.allocated_tokens, 300);
        assert_eq!(code.allocated_tokens, 250);
        assert!(allocation.occupied_tokens <= allocation.usable_tokens);
        assert!(allocation.pressure_percent <= 100);

        let large_protected = AllocationInput {
            total_capacity_tokens: 1_000,
            reserved_tokens: 200,
            requests: vec![
                request(ContextShareKind::ProjectKnowledge, 500, false),
                request(ContextShareKind::CodeAndDocuments, 400, false),
                request(ContextShareKind::ProtectedInstructions, 500, true),
            ],
        };
        let allocation = allocate_context(&large_protected).expect("allocation");
        assert_eq!(allocation.lines[2].allocated_tokens, 500);
        assert_eq!(allocation.lines[0].allocated_tokens, 100);
        assert_eq!(allocation.lines[1].allocated_tokens, 200);
        assert_eq!(allocation.occupied_tokens, 800);
        assert!(allocation.occupied_tokens <= allocation.usable_tokens);
        assert!(allocation.pressure_percent <= 100);
    }

    #[test]
    fn allocation_rejects_duplicate_kinds() {
        let duplicate = AllocationInput {
            total_capacity_tokens: 1_000,
            reserved_tokens: 200,
            requests: vec![
                request(ContextShareKind::ToolResults, 10, false),
                request(ContextShareKind::ToolResults, 20, false),
            ],
        };
        assert_eq!(
            allocate_context(&duplicate).expect_err("duplicate").label(),
            "context_allocation"
        );
    }

    #[test]
    fn rotation_resource_bounds_and_release() {
        let resource = RotationResource {
            tokens_before: 500,
            tokens_after: 120,
        };
        resource.validate().expect("bounded");
        assert_eq!(resource.released_tokens(), 380);
        let oversized = RotationResource {
            tokens_before: MAX_CONTEXT_RESOURCE_TOKENS + 1,
            tokens_after: 0,
        };
        assert_eq!(
            oversized.validate().expect_err("too big").label(),
            "context_rotation"
        );
    }
}
