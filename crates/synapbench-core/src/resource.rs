use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum length in bytes of a named resource identifier.
pub const MAX_RESOURCE_NAME_CHARS: usize = 128;
/// Minimum named-resource lease timeout in seconds.
pub const MIN_RESOURCE_LEASE_SECONDS: u32 = 1;
/// Maximum named-resource lease timeout in seconds.
pub const MAX_RESOURCE_LEASE_SECONDS: u32 = 3600;
/// Maximum waiting retry delay in seconds after resource contention.
pub const MAX_RESOURCE_WAIT_SECONDS: u32 = 3600;
/// Bound on named-resource lease listing rows.
pub const MAX_RESOURCE_LEASE_LIST: usize = 128;

/// True when `name` is a bounded named-resource identifier: 1–128 ASCII
/// characters from `[A-Za-z0-9_.:-]`, excluding the exact `.` and `..`
/// tokens. The grammar admits no path separator, so filesystem paths cannot
/// be expressed as named resources.
pub fn is_valid_resource_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_RESOURCE_NAME_CHARS
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

/// Closed set of named-resource kinds. Files are not named resources and stay
/// with the worktree/ADR 0036 rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    Device,
    Host,
    BrowserProfile,
    Account,
    ExternalApiTarget,
}

impl ResourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Host => "host",
            Self::BrowserProfile => "browser_profile",
            Self::Account => "account",
            Self::ExternalApiTarget => "external_api_target",
        }
    }
}

impl fmt::Display for ResourceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown resource kind: {0}")]
pub struct UnknownResourceKind(pub String);

impl FromStr for ResourceKind {
    type Err = UnknownResourceKind;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "device" => Ok(Self::Device),
            "host" => Ok(Self::Host),
            "browser_profile" => Ok(Self::BrowserProfile),
            "account" => Ok(Self::Account),
            "external_api_target" => Ok(Self::ExternalApiTarget),
            other => Err(UnknownResourceKind(other.to_string())),
        }
    }
}

/// Exclusive/shared named-resource lease mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceLeaseMode {
    Exclusive,
    Shared,
}

impl ResourceLeaseMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exclusive => "exclusive",
            Self::Shared => "shared",
        }
    }
}

impl fmt::Display for ResourceLeaseMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown resource lease mode: {0}")]
pub struct UnknownResourceLeaseMode(pub String);

impl FromStr for ResourceLeaseMode {
    type Err = UnknownResourceLeaseMode;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "exclusive" => Ok(Self::Exclusive),
            "shared" => Ok(Self::Shared),
            other => Err(UnknownResourceLeaseMode(other.to_string())),
        }
    }
}

/// Durable named-resource lease lifecycle state. Rows are retained in every
/// state so resource lease epochs stay monotonic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceLeaseState {
    Active,
    Released,
    Expired,
}

impl ResourceLeaseState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Released => "released",
            Self::Expired => "expired",
        }
    }
}

impl fmt::Display for ResourceLeaseState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown resource lease state: {0}")]
pub struct UnknownResourceLeaseState(pub String);

impl FromStr for ResourceLeaseState {
    type Err = UnknownResourceLeaseState;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "active" => Ok(Self::Active),
            "released" => Ok(Self::Released),
            "expired" => Ok(Self::Expired),
            other => Err(UnknownResourceLeaseState(other.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_kinds_round_trip_and_reject_files() {
        for kind in [
            ResourceKind::Device,
            ResourceKind::Host,
            ResourceKind::BrowserProfile,
            ResourceKind::Account,
            ResourceKind::ExternalApiTarget,
        ] {
            assert_eq!(ResourceKind::from_str(kind.as_str()).expect("parse"), kind);
        }
        for rejected in ["file", "path", "directory", "Device", ""] {
            assert_eq!(
                ResourceKind::from_str(rejected),
                Err(UnknownResourceKind(rejected.to_string()))
            );
        }
    }

    #[test]
    fn resource_names_are_bounded_tokens_without_paths() {
        for name in [
            "printer-1",
            "laptop.local",
            "browser:chrome-profile_1",
            "api.example.com:443",
            "account_42",
        ] {
            assert!(is_valid_resource_name(name), "valid name rejected: {name}");
        }
        let oversized = "a".repeat(MAX_RESOURCE_NAME_CHARS + 1);
        for name in [
            "",
            ".",
            "..",
            "path/to/device",
            "path\\device",
            "device name",
            "device\nname",
            "device\u{0000}",
            oversized.as_str(),
        ] {
            assert!(
                !is_valid_resource_name(name),
                "invalid name accepted: {name:?}"
            );
        }
        assert!(is_valid_resource_name(&"a".repeat(MAX_RESOURCE_NAME_CHARS)));
    }

    #[test]
    fn modes_and_states_round_trip() {
        for mode in [ResourceLeaseMode::Exclusive, ResourceLeaseMode::Shared] {
            assert_eq!(
                ResourceLeaseMode::from_str(mode.as_str()).expect("parse"),
                mode
            );
        }
        assert!(ResourceLeaseMode::from_str("write").is_err());
        for state in [
            ResourceLeaseState::Active,
            ResourceLeaseState::Released,
            ResourceLeaseState::Expired,
        ] {
            assert_eq!(
                ResourceLeaseState::from_str(state.as_str()).expect("parse"),
                state
            );
        }
        assert!(ResourceLeaseState::from_str("cancelled").is_err());
    }
}
