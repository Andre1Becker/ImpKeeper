//! Data classes and provider disclosure profiles (Q278, ADR 0195).

/// Fixed data classes. Anything not classified counts as `confidential`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DataClass {
    Public,
    Internal,
    #[default]
    Confidential,
    Personal,
    Secret,
}

impl DataClass {
    pub fn from_label(label: &str) -> Self {
        match label {
            "public" => Self::Public,
            "internal" => Self::Internal,
            "personal" => Self::Personal,
            "secret" => Self::Secret,
            _ => Self::Confidential,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Confidential => "confidential",
            Self::Personal => "personal",
            Self::Secret => "secret",
        }
    }
}

/// The value of a profile field nobody has sourced.
pub const UNKNOWN: &str = "unknown";
const MAX_TERM_CHARS: usize = 64;
const MAX_SOURCE_CHARS: usize = 200;

/// What an operator sourced about one provider route's terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisclosureProfile {
    /// Region or residency.
    pub region: String,
    pub retention: String,
    /// `none`, `used` or `unknown`.
    pub training_use: String,
    pub source: String,
    /// `YYYY-MM-DD` or `unknown`.
    pub source_date: String,
}

impl Default for DisclosureProfile {
    fn default() -> Self {
        Self {
            region: UNKNOWN.into(),
            retention: UNKNOWN.into(),
            training_use: UNKNOWN.into(),
            source: UNKNOWN.into(),
            source_date: UNKNOWN.into(),
        }
    }
}

fn bounded(value: &str, max: usize) -> bool {
    !value.trim().is_empty()
        && value.trim() == value
        && value.chars().count() <= max
        && !value.chars().any(|c| c.is_control() || c == '@')
}

fn valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    shaped
        && matches!(value[5..7].parse(), Ok(1..=12_u8))
        && matches!(value[8..].parse(), Ok(1..=31_u8))
}

impl DisclosureProfile {
    /// Bounds every value. The error is the name of the refused field.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !bounded(&self.region, MAX_TERM_CHARS) {
            return Err("region");
        }
        if !bounded(&self.retention, MAX_TERM_CHARS) {
            return Err("retention");
        }
        if !matches!(self.training_use.as_str(), "none" | "used" | UNKNOWN) {
            return Err("training_use");
        }
        if !bounded(&self.source, MAX_SOURCE_CHARS) {
            return Err("source");
        }
        if self.source_date != UNKNOWN && !valid_date(&self.source_date) {
            return Err("source_date");
        }
        Ok(())
    }
}

macro_rules! refusal {
    ($class:expr, $field:literal) => {
        match $class {
            DataClass::Internal => concat!("disclosure_internal_", $field),
            DataClass::Personal => concat!("disclosure_personal_", $field),
            _ => concat!("disclosure_confidential_", $field),
        }
    };
}

/// Whether a route with `profile` may receive data of `class`. The refusal is a
/// fixed label naming the class and the first profile field that does not carry
/// it; it never holds a profile value or content.
pub fn check_disclosure(
    class: DataClass,
    profile: Option<&DisclosureProfile>,
) -> Result<(), &'static str> {
    match class {
        DataClass::Public => return Ok(()),
        DataClass::Secret => return Err("disclosure_secret_never_sent"),
        _ => {}
    }
    let unknown = DisclosureProfile::default();
    let profile = profile
        .filter(|profile| profile.validate().is_ok())
        .unwrap_or(&unknown);
    if profile.source == UNKNOWN {
        return Err(refusal!(class, "source"));
    }
    if profile.source_date == UNKNOWN {
        return Err(refusal!(class, "source_date"));
    }
    if profile.training_use != "none" {
        return Err(refusal!(class, "training_use"));
    }
    if class == DataClass::Internal {
        return Ok(());
    }
    if profile.retention == UNKNOWN {
        return Err(refusal!(class, "retention"));
    }
    if profile.region == UNKNOWN {
        return Err(refusal!(class, "region"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete() -> DisclosureProfile {
        DisclosureProfile {
            region: "eu".into(),
            retention: "30 days".into(),
            training_use: "none".into(),
            source: "provider terms".into(),
            source_date: "2026-12-01".into(),
        }
    }

    #[test]
    fn unclassified_is_confidential_and_secret_is_never_carried() {
        assert_eq!(DataClass::default(), DataClass::Confidential);
        assert_eq!(DataClass::from_label(""), DataClass::Confidential);
        assert_eq!(DataClass::from_label("Public"), DataClass::Confidential);
        assert_eq!(
            check_disclosure(DataClass::Secret, Some(&complete())),
            Err("disclosure_secret_never_sent")
        );
    }

    #[test]
    fn each_missing_term_is_named_for_the_class() {
        assert_eq!(check_disclosure(DataClass::Public, None), Ok(()));
        assert_eq!(
            check_disclosure(DataClass::Confidential, None),
            Err("disclosure_confidential_source")
        );
        let mut profile = complete();
        profile.retention = UNKNOWN.into();
        assert_eq!(
            check_disclosure(DataClass::Internal, Some(&profile)),
            Ok(())
        );
        assert_eq!(
            check_disclosure(DataClass::Personal, Some(&profile)),
            Err("disclosure_personal_retention")
        );
        profile = complete();
        profile.training_use = "used".into();
        assert_eq!(
            check_disclosure(DataClass::Internal, Some(&profile)),
            Err("disclosure_internal_training_use")
        );
        assert_eq!(
            check_disclosure(DataClass::Confidential, Some(&complete())),
            Ok(())
        );
    }

    #[test]
    fn unbounded_values_are_refused_by_field() {
        let mut profile = complete();
        profile.region = "x".repeat(MAX_TERM_CHARS + 1);
        assert_eq!(profile.validate(), Err("region"));
        profile = complete();
        profile.source_date = "2026-13-01".into();
        assert_eq!(profile.validate(), Err("source_date"));
        profile = complete();
        profile.training_use = "maybe".into();
        assert_eq!(profile.validate(), Err("training_use"));
        profile = complete();
        profile.source = "https://user:pw@example.invalid".into();
        assert_eq!(profile.validate(), Err("source"));
    }
}
