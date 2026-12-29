//! The product API's doctor report (ADR 0196): this executable's own
//! `doctor --json` in a child process. The serving process must not open and
//! close the database files itself, which would drop the locks its SQLite
//! connections hold.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use impkeeper_security::product_api::{ProductDataError, ProductDoctorSource};
use serde_json::Value;

const MAX_REPORT_BYTES: u64 = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Doctor of the served state database with its default options. Runs are
/// serialized and waiting requests are not capped.
pub struct ApiDoctor {
    db: PathBuf,
    running: Mutex<()>,
}

impl ApiDoctor {
    pub fn new(db: PathBuf) -> Self {
        Self {
            db,
            running: Mutex::new(()),
        }
    }
}

/// The report `command` prints. A failing report exits 1 and is still one.
fn run(mut command: Command, timeout: Duration) -> Option<Value> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut text = Vec::new();
        stdout
            .take(MAX_REPORT_BYTES + 1)
            .read_to_end(&mut text)
            .ok()?;
        Some(text)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
            _ => break None,
        }
    };
    if status.is_none() {
        // A killed doctor cannot remove its snapshot: the owner-only database
        // copy can stay in the temporary directory.
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    let text = reader.join().ok()??;
    if !matches!(status?.code(), Some(0 | 1)) || text.len() as u64 > MAX_REPORT_BYTES {
        return None;
    }
    serde_json::from_slice(&text).ok()
}

impl ProductDoctorSource for ApiDoctor {
    fn report(&self) -> Result<Value, ProductDataError> {
        let _running = self
            .running
            .lock()
            .map_err(|_| ProductDataError::Unavailable)?;
        // The running binary, also after the file on disk was replaced.
        let mut command = Command::new("/proc/self/exe");
        command.args(["doctor", "--json", "--db"]).arg(&self.db);
        run(command, TIMEOUT).ok_or(ProductDataError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_timely_bounded_report_is_returned() {
        let shell = |script: &str, seconds| {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            run(command, Duration::from_secs(seconds))
        };
        assert!(shell("echo '{}'; exit 1", 10).is_some(), "failing report");
        assert!(shell("echo '{}'; exit 2", 10).is_none());
        assert!(shell("echo not-json", 10).is_none());
        assert!(shell("echo '{}'; exec sleep 30", 1).is_none());
        assert!(shell("printf '\"%070000d\"' 0", 10).is_none());
    }
}
