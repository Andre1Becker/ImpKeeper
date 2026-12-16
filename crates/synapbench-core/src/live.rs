use thiserror::Error;

/// Default CI and local runs authorize no live provider calls. A live call is
/// only permitted with both an explicit opt-in flag and a recorded positive
/// cost ceiling (Round 10 Q187; WP00 decision review blocker).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveCallPolicy {
    allow_live_calls: bool,
    cost_ceiling_eur: Option<f64>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LiveCallDenied {
    #[error("live provider calls are disabled by default")]
    NotAllowed,
    #[error("a recorded cost ceiling is required before live provider calls")]
    MissingCostCeiling,
    #[error("cost ceiling must be a positive finite number")]
    InvalidCostCeiling,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveCallAuthorization {
    pub cost_ceiling_eur: f64,
}

impl LiveCallPolicy {
    pub fn from_values(allow_live_calls: bool, cost_ceiling_eur: Option<f64>) -> Self {
        Self {
            allow_live_calls,
            cost_ceiling_eur,
        }
    }

    pub fn from_env() -> Self {
        let allow_live_calls = std::env::var("SYNAPBENCH_ALLOW_LIVE_CALLS")
            .map(|v| v == "1")
            .unwrap_or(false);
        let cost_ceiling_eur = std::env::var("SYNAPBENCH_COST_CEILING_EUR")
            .ok()
            .and_then(|v| v.parse::<f64>().ok());
        Self::from_values(allow_live_calls, cost_ceiling_eur)
    }

    pub fn authorize(&self) -> Result<LiveCallAuthorization, LiveCallDenied> {
        if !self.allow_live_calls {
            return Err(LiveCallDenied::NotAllowed);
        }
        match self.cost_ceiling_eur {
            None => Err(LiveCallDenied::MissingCostCeiling),
            Some(ceiling) if !ceiling.is_finite() || ceiling <= 0.0 => {
                Err(LiveCallDenied::InvalidCostCeiling)
            }
            Some(ceiling) => Ok(LiveCallAuthorization {
                cost_ceiling_eur: ceiling,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_denies_live_calls() {
        let policy = LiveCallPolicy::from_values(false, None);
        assert_eq!(policy.authorize(), Err(LiveCallDenied::NotAllowed));
    }

    #[test]
    fn allow_flag_without_ceiling_is_denied() {
        let policy = LiveCallPolicy::from_values(true, None);
        assert_eq!(policy.authorize(), Err(LiveCallDenied::MissingCostCeiling));
        let policy = LiveCallPolicy::from_values(true, Some(0.0));
        assert_eq!(policy.authorize(), Err(LiveCallDenied::InvalidCostCeiling));
        let policy = LiveCallPolicy::from_values(true, Some(f64::NAN));
        assert_eq!(policy.authorize(), Err(LiveCallDenied::InvalidCostCeiling));
    }

    #[test]
    fn explicit_flag_and_ceiling_authorizes() {
        let policy = LiveCallPolicy::from_values(true, Some(12.5));
        assert_eq!(
            policy.authorize(),
            Ok(LiveCallAuthorization {
                cost_ceiling_eur: 12.5
            })
        );
    }
}
