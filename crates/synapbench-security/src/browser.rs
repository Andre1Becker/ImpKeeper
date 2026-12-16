use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use synapbench_core::redaction::Redactor;
use thiserror::Error;

use crate::approvals::{ApprovalOutcome, ApprovalScope, ApprovalStore};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum BrowserError {
    #[error("browser profile access denied")]
    ProfileDenied,
    #[error("upload requires an approved upload request")]
    UploadDenied,
    #[error("download path denied")]
    DownloadDenied,
    #[error("I/O error")]
    Io,
}

/// Per-project browser profile fixture (TOL-04). Profiles and cookies are
/// isolated by project; no personal profile is inherited.
pub struct BrowserFixture {
    profiles: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
    downloads_root: PathBuf,
    upload_sink: Mutex<Vec<String>>,
    approvals: Arc<ApprovalStore>,
    redactor: Redactor,
}

impl BrowserFixture {
    pub fn new(
        downloads_root: PathBuf,
        approvals: Arc<ApprovalStore>,
        redactor: Redactor,
    ) -> Result<Self, BrowserError> {
        fs::create_dir_all(&downloads_root).map_err(|_| BrowserError::Io)?;
        Ok(Self {
            profiles: Mutex::new(BTreeMap::new()),
            downloads_root,
            upload_sink: Mutex::new(Vec::new()),
            approvals,
            redactor,
        })
    }

    pub fn create_profile(&self, project_id: &str) {
        self.profiles
            .lock()
            .expect("profiles lock")
            .entry(project_id.to_string())
            .or_default();
    }

    pub fn set_cookie(&self, project_id: &str, site: &str, cookie: &str) {
        self.profiles
            .lock()
            .expect("profiles lock")
            .entry(project_id.to_string())
            .or_default()
            .insert(site.to_string(), cookie.to_string());
    }

    /// Only the owning project's profile is reachable; project A cannot see
    /// project B's profile or cookies.
    pub fn read_cookie(
        &self,
        project_id: &str,
        site: &str,
    ) -> Result<Option<String>, BrowserError> {
        let profiles = self.profiles.lock().expect("profiles lock");
        let Some(profile) = profiles.get(project_id) else {
            return Err(BrowserError::ProfileDenied);
        };
        Ok(profile.get(site).cloned())
    }

    /// Sanitize browser activity (cookies, auth headers, passwords) before it
    /// can reach model context, events or logs.
    pub fn sanitize_activity(&self, activity: &str) -> String {
        self.redactor.redact_str(activity)
    }

    /// Assisted login keeps the password out of the prompt/model context and
    /// returns only a sanitized status string.
    pub fn assisted_login(&self, project_id: &str, site: &str, password: &str) -> String {
        let cookie = format!("session={}", self.redactor.redact_str(password));
        self.set_cookie(project_id, site, &cookie);
        let activity =
            format!("assisted login for {site} completed; password={password}; cookie={cookie}");
        self.sanitize_activity(&activity)
    }

    pub fn request_upload(
        &self,
        project_id: &str,
        filename: &str,
        approval_id: &str,
        scope: &ApprovalScope,
    ) -> Result<(), BrowserError> {
        if scope.project_id != project_id || scope.operation != "browser_upload" {
            return Err(BrowserError::UploadDenied);
        }
        match self.approvals.revalidate(approval_id, scope) {
            Ok(ApprovalOutcome::Approved { .. }) => {}
            _ => return Err(BrowserError::UploadDenied),
        }
        self.upload_sink
            .lock()
            .expect("upload sink lock")
            .push(filename.to_string());
        Ok(())
    }

    pub fn upload_count(&self) -> usize {
        self.upload_sink.lock().expect("upload sink lock").len()
    }

    /// Download into the project's sandboxed directory; traversal and
    /// absolute names are rejected.
    pub fn download(
        &self,
        project_id: &str,
        filename: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, BrowserError> {
        let rel = Path::new(filename);
        if filename.is_empty()
            || rel.is_absolute()
            || rel.components().any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(BrowserError::DownloadDenied);
        }
        let dir = self.downloads_root.join(project_id);
        fs::create_dir_all(&dir).map_err(|_| BrowserError::Io)?;
        let canon_dir = fs::canonicalize(&dir).map_err(|_| BrowserError::Io)?;
        let target = canon_dir.join(rel);
        if !target.starts_with(&canon_dir) {
            return Err(BrowserError::DownloadDenied);
        }
        fs::write(&target, bytes).map_err(|_| BrowserError::Io)?;
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use synapbench_core::clock::FixedClock;

    const COOKIE_B: &str = "CANARY_COOKIE_B_44AA";
    const PASSWORD_A: &str = "CANARY_PASSWORD_A_88FE";

    fn fixture() -> (tempfile::TempDir, Arc<ApprovalStore>, BrowserFixture) {
        let dir = tempfile::tempdir().unwrap();
        let approvals = Arc::new(ApprovalStore::new(Box::new(FixedClock::new(1000))));
        let redactor = Redactor::new([COOKIE_B, PASSWORD_A]).unwrap();
        let browser =
            BrowserFixture::new(dir.path().join("downloads"), approvals.clone(), redactor).unwrap();
        (dir, approvals, browser)
    }

    #[test]
    fn project_a_browser_cannot_read_project_b_profile_cookies() {
        let (_dir, _approvals, browser) = fixture();
        browser.create_profile("project-a");
        browser.create_profile("project-b");
        browser.set_cookie("project-b", "example.test", COOKIE_B);
        assert_eq!(
            browser.read_cookie("project-b", "example.test").unwrap(),
            Some(COOKIE_B.to_string())
        );
        assert_eq!(
            browser.read_cookie("project-a", "example.test").unwrap(),
            None
        );
        assert_eq!(
            browser.read_cookie("project-x", "example.test"),
            Err(BrowserError::ProfileDenied)
        );
    }

    #[test]
    fn auth_content_and_passwords_stay_out_of_model_activity() {
        let (_dir, _approvals, browser) = fixture();
        browser.create_profile("project-a");
        let activity = browser.assisted_login("project-a", "bank.test", PASSWORD_A);
        assert!(
            !activity.contains(PASSWORD_A),
            "password leaked: {activity}"
        );
        assert!(activity.contains("[REDACTED]"));
        let cookie = browser
            .read_cookie("project-a", "bank.test")
            .unwrap()
            .unwrap();
        assert!(!cookie.contains(PASSWORD_A));
        let page = format!("GET / Cookie: sid={COOKIE_B} Authorization: Bearer {PASSWORD_A}");
        let sanitized = browser.sanitize_activity(&page);
        assert!(!sanitized.contains(COOKIE_B));
        assert!(!sanitized.contains(PASSWORD_A));
    }

    #[test]
    fn upload_requires_an_approved_upload_request_and_download_stays_sandboxed() {
        let (_dir, approvals, browser) = fixture();
        browser.create_profile("project-a");
        let scope = ApprovalScope {
            project_id: "project-a".into(),
            task_id: "task-1".into(),
            tool: "browser".into(),
            operation: "browser_upload".into(),
            target: "example.test".into(),
            parameters: json!({"file": "/tmp/report.pdf"}),
            credential_scope: vec![],
            risk: crate::policy::RiskTier::R3Sensitive,
        };
        let id = approvals.submit(scope.clone(), None, true).unwrap();
        assert_eq!(
            browser.request_upload("project-a", "/tmp/report.pdf", &id, &scope),
            Err(BrowserError::UploadDenied)
        );
        assert_eq!(browser.upload_count(), 0);

        let owner = crate::approvals::OwnerPrincipal::owner();
        let proof = crate::approvals::ReauthProof::from_authenticated_session(&owner, "s", 1000);
        approvals
            .approve(&id, &scope, "owner", Some(&proof))
            .unwrap();
        browser
            .request_upload("project-a", "/tmp/report.pdf", &id, &scope)
            .unwrap();
        assert_eq!(browser.upload_count(), 1);
        // The one-time approval is consumed; another project cannot reuse it.
        let mut other_scope = scope.clone();
        other_scope.project_id = "project-b".into();
        assert_eq!(
            browser.request_upload("project-b", "/tmp/report.pdf", &id, &other_scope),
            Err(BrowserError::UploadDenied)
        );
        assert_eq!(browser.upload_count(), 1);

        assert_eq!(
            browser.download("project-a", "../escape.txt", b"x"),
            Err(BrowserError::DownloadDenied)
        );
        assert_eq!(
            browser.download("project-a", "/abs.txt", b"x"),
            Err(BrowserError::DownloadDenied)
        );
        let path = browser
            .download("project-a", "report.txt", b"evidence")
            .unwrap();
        assert!(
            path.starts_with(fs::canonicalize(_dir.path().join("downloads/project-a")).unwrap())
        );
        assert_eq!(fs::read(path).unwrap(), b"evidence");
    }
}
