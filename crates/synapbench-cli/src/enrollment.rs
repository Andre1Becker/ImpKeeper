//! Operator one-time enrollment-token command group (`enrollment ...`).

use std::path::PathBuf;

use clap::{Args, Subcommand};
use serde_json::{Value, json};
use synapbench_security::enrollment::{
    generate_enrollment_token, read_enrollment_token_file, rotate_enrollment_token_file,
    write_new_enrollment_token_file,
};

#[derive(Debug, Args)]
pub struct EnrollmentArgs {
    #[command(subcommand)]
    pub command: EnrollmentCommand,
}

#[derive(Debug, Subcommand)]
pub enum EnrollmentCommand {
    /// Generate a new one-time enrollment token file (mode 0600).
    Issue(EnrollmentTokenFileArgs),
    /// Print the validated one-time enrollment token for the enrollment header.
    Show(EnrollmentTokenFileArgs),
    /// Replace an existing one-time enrollment token file with a fresh token atomically.
    Reissue(EnrollmentTokenFileArgs),
}

#[derive(Debug, Args)]
pub struct EnrollmentTokenFileArgs {
    /// Path of the one-time enrollment token file (outside the repository).
    #[arg(long)]
    pub token_file: PathBuf,
}

pub fn run(args: &EnrollmentArgs) -> Result<Value, Box<dyn std::error::Error>> {
    match &args.command {
        EnrollmentCommand::Issue(file) => {
            let token = generate_enrollment_token()?;
            write_new_enrollment_token_file(&file.token_file, &token)?;
            Ok(json!({
                "token_file": file.token_file.display().to_string(),
                "issued": true
            }))
        }
        EnrollmentCommand::Show(file) => {
            let token = read_enrollment_token_file(&file.token_file)?;
            Ok(json!({
                "token_file": file.token_file.display().to_string(),
                "enrollment_token": token
            }))
        }
        EnrollmentCommand::Reissue(file) => {
            rotate_enrollment_token_file(&file.token_file)?;
            Ok(json!({
                "token_file": file.token_file.display().to_string(),
                "reissued": true
            }))
        }
    }
}
