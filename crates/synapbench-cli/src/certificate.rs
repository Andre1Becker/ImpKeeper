//! Self-signed LAN TLS certificate generation command group (`certificate ...`).

use std::path::PathBuf;

use clap::{Args, Subcommand};
use serde_json::{Value, json};
use synapbench_core::clock::{Clock, SystemClock};
use synapbench_security::certificate::{
    DEFAULT_COMMON_NAME, DEFAULT_VALIDITY_DAYS, generate_certificate,
};

#[derive(Debug, Args)]
pub struct CertificateArgs {
    #[command(subcommand)]
    pub command: CertificateCommand,
}

#[derive(Debug, Subcommand)]
pub enum CertificateCommand {
    /// Generate a self-signed ECDSA P-256 TLS certificate/key pair for `synapbench serve`.
    Generate(CertificateGenerateArgs),
}

#[derive(Debug, Args)]
pub struct CertificateGenerateArgs {
    /// PEM certificate output path (mode 0644; must not exist).
    #[arg(long)]
    pub cert_file: PathBuf,
    /// PEM private key output path (mode 0600; must not exist).
    #[arg(long)]
    pub key_file: PathBuf,
    /// Subject alternative name (repeatable): bare IPv4/IPv6 address or DNS name.
    #[arg(long = "san", required = true)]
    pub sans: Vec<String>,
    /// Validity in days (1..=365).
    #[arg(long, default_value_t = DEFAULT_VALIDITY_DAYS)]
    pub days: u32,
    /// Certificate common name (1..=64 visible non-whitespace ASCII characters, 0x21..=0x7e).
    #[arg(long, default_value = DEFAULT_COMMON_NAME)]
    pub common_name: String,
}

pub fn run(args: &CertificateArgs) -> Result<Value, Box<dyn std::error::Error>> {
    match &args.command {
        CertificateCommand::Generate(generate) => {
            let now = SystemClock.now_unix_seconds();
            let generated = generate_certificate(
                &generate.cert_file,
                &generate.key_file,
                &generate.sans,
                generate.days,
                &generate.common_name,
                now,
            )?;
            Ok(json!({
                "cert_file": generated.cert_file,
                "key_file": generated.key_file,
                "generated": true,
                "san": generated.san,
                "not_before": generated.not_before,
                "not_after": generated.not_after,
                "sha256_fingerprint": generated.sha256_fingerprint
            }))
        }
    }
}
