//! WP11 Q99 escalation and effort-reduction decision (beta D10, adaptive
//! routing contract 2, ADR 0209). Deterministic library and decision-record
//! level only: a decision never sends a provider request, handover or task
//! transition and never silently breaks a pin.

use impkeeper_core::adaptive_routing::{
    ADAPTIVE_ESCALATION_DECISION_LABEL, ESCALATION_POLICY_VERSION, EscalationAction,
    EscalationEffortDecision, EscalationTrigger, PhaseClass, RoutingBasis,
    expected_continuity_risk, next_effort_label,
};

use crate::contract::Effort;

/// Decision over one phase: escalate on `complexity`, `failed_check` or
/// `missing_capability`, reduce effort by one step for a routine phase without
/// triggers, keep otherwise. Duplicate triggers fail closed with
/// `adaptive_escalation_decision`; the recorded trigger list is always in the
/// fixed order. The resulting record always carries `pin_preserved = true`.
pub fn decide_escalation(
    phase_class: PhaseClass,
    triggers: &[EscalationTrigger],
    current_effort: Option<Effort>,
    pinned: bool,
    handover_required: bool,
) -> Result<EscalationEffortDecision, &'static str> {
    let mut sorted = triggers.to_vec();
    sorted.sort();
    if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(ADAPTIVE_ESCALATION_DECISION_LABEL);
    }
    let action = if !sorted.is_empty() {
        EscalationAction::Escalate
    } else if phase_class == PhaseClass::Routine {
        EscalationAction::ReduceEffort
    } else {
        EscalationAction::Keep
    };
    let current = current_effort.map(|effort| effort.as_str().to_string());
    let next = next_effort_label(current.as_deref(), action);
    let decision = EscalationEffortDecision {
        contract_version: impkeeper_core::ADAPTIVE_ROUTING_CONTRACT_VERSION,
        escalation_policy_version: ESCALATION_POLICY_VERSION,
        phase_class,
        triggers: sorted.clone(),
        action,
        effort_changed: next != current,
        current_effort: current,
        next_effort: next,
        basis: RoutingBasis::RuleBased,
        pinned,
        pin_preserved: true,
        handover_required,
        handover_cost_charged: handover_required,
        continuity_risk: expected_continuity_risk(handover_required, &sorted),
    };
    decision.validate()?;
    Ok(decision)
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::adaptive_routing::ContinuityRisk;

    #[test]
    fn failed_check_escalates_effort_and_charges_handover_cost() {
        let decision = decide_escalation(
            PhaseClass::Standard,
            &[EscalationTrigger::FailedCheck],
            Some(Effort::Medium),
            true,
            true,
        )
        .expect("decision");
        assert_eq!(decision.action, EscalationAction::Escalate);
        assert_eq!(decision.current_effort.as_deref(), Some("medium"));
        assert_eq!(decision.next_effort.as_deref(), Some("high"));
        assert!(decision.effort_changed);
        assert!(decision.pin_preserved);
        assert!(decision.handover_cost_charged);
        assert_eq!(decision.continuity_risk, ContinuityRisk::High);
        let line = decision.to_json_line().expect("line");
        assert_eq!(EscalationEffortDecision::parse_json(&line), Ok(decision));
    }

    #[test]
    fn routine_phase_reduces_effort_and_complexity_escalates_with_fixed_trigger_order() {
        let routine = decide_escalation(PhaseClass::Routine, &[], Some(Effort::High), false, false)
            .expect("decision");
        assert_eq!(routine.action, EscalationAction::ReduceEffort);
        assert_eq!(routine.next_effort.as_deref(), Some("medium"));
        assert!(routine.effort_changed);
        assert_eq!(routine.continuity_risk, ContinuityRisk::Low);
        assert!(!routine.handover_cost_charged);

        let complex = decide_escalation(
            PhaseClass::Complex,
            &[
                EscalationTrigger::MissingCapability,
                EscalationTrigger::Complexity,
            ],
            Some(Effort::Low),
            false,
            true,
        )
        .expect("decision");
        assert_eq!(complex.action, EscalationAction::Escalate);
        assert_eq!(
            complex.triggers,
            vec![
                EscalationTrigger::Complexity,
                EscalationTrigger::MissingCapability
            ]
        );
        assert_eq!(complex.next_effort.as_deref(), Some("medium"));
        assert_eq!(complex.continuity_risk, ContinuityRisk::Medium);

        let keep = decide_escalation(PhaseClass::Standard, &[], Some(Effort::Low), false, false)
            .expect("decision");
        assert_eq!(keep.action, EscalationAction::Keep);
        assert_eq!(keep.next_effort.as_deref(), Some("low"));
        assert!(!keep.effort_changed);
    }

    #[test]
    fn effort_ceilings_floors_and_absent_or_adaptive_effort_are_deterministic() {
        let ceiling = decide_escalation(
            PhaseClass::Complex,
            &[EscalationTrigger::Complexity],
            Some(Effort::ExtraHigh),
            false,
            false,
        )
        .expect("decision");
        assert_eq!(ceiling.next_effort.as_deref(), Some("extra_high"));
        assert!(!ceiling.effort_changed);

        let floor = decide_escalation(
            PhaseClass::Routine,
            &[],
            Some(Effort::Minimal),
            false,
            false,
        )
        .expect("decision");
        assert_eq!(floor.next_effort.as_deref(), Some("minimal"));
        assert!(!floor.effort_changed);

        let absent = decide_escalation(
            PhaseClass::Complex,
            &[EscalationTrigger::FailedCheck],
            None,
            false,
            false,
        )
        .expect("decision");
        assert!(absent.current_effort.is_none());
        assert!(absent.next_effort.is_none());
        assert!(!absent.effort_changed);

        let adaptive = decide_escalation(
            PhaseClass::Complex,
            &[EscalationTrigger::Complexity],
            Some(Effort::Adaptive),
            false,
            false,
        )
        .expect("decision");
        assert_eq!(adaptive.next_effort.as_deref(), Some("adaptive"));
        assert!(!adaptive.effort_changed);
    }

    #[test]
    fn duplicate_triggers_fail_closed_and_a_pin_is_preserved() {
        assert_eq!(
            decide_escalation(
                PhaseClass::Standard,
                &[EscalationTrigger::Complexity, EscalationTrigger::Complexity],
                Some(Effort::Medium),
                false,
                false
            ),
            Err(ADAPTIVE_ESCALATION_DECISION_LABEL)
        );
        let pinned = decide_escalation(
            PhaseClass::Complex,
            &[EscalationTrigger::MissingCapability],
            Some(Effort::Low),
            true,
            false,
        )
        .expect("decision");
        assert!(pinned.pinned);
        assert!(pinned.pin_preserved);
        let mut broken = pinned;
        broken.pin_preserved = false;
        assert_eq!(broken.validate(), Err(ADAPTIVE_ESCALATION_DECISION_LABEL));
    }
}
