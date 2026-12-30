//! WP03 provider adapters, normalized streaming contract, capability registry,
//! model consent lifecycle, decision-model adapters and loopback fixtures.
//!
//! All provider traffic in this crate is exercised through synthetic fixtures
//! and loopback transports; no live provider call is authorized or possible
//! through the fixture transport.

pub mod adapters;
pub mod adaptive_escalation;
pub mod adaptive_recommendation;
pub mod adaptive_router;
pub mod backoff;
pub mod capability;
pub mod client;
pub mod contract;
pub mod decision;
pub mod fixture_server;
pub mod gemini_cloudcode;
pub mod live_smoke;
pub mod live_transport;
pub mod oauth_client_discovery;
pub mod quota_failover;
pub mod quota_probe;
pub mod quota_usage;
pub mod subscription;
pub mod transport;

/// Version of the provider adapter and stream event contract.
pub const PROVIDER_CONTRACT_VERSION: u32 = 8;
