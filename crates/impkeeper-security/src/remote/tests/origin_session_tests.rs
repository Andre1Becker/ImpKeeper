use super::*;

fn start_with_session_store(clock: Arc<FixedClock>, dir: &Path, read_only: bool) -> RunningServer {
    start_with_stores(clock, dir, read_only, None)
}

fn start_with_stores(
    clock: Arc<FixedClock>,
    dir: &Path,
    read_only: bool,
    tokens: Option<Arc<EnrollmentTokenStore>>,
) -> RunningServer {
    struct SharedClock(Arc<FixedClock>);
    impl Clock for SharedClock {
        fn now_unix_seconds(&self) -> i64 {
            self.0.now_unix_seconds()
        }
    }
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(clock));
    let audit = Arc::new(AuditLog::open(&dir.join("audit.db"), clock.clone()).unwrap());
    let mut config = RemoteConfig::loopback("127.0.0.1:0".parse().unwrap());
    config.allowed_origins = vec!["http://app.local".into()];
    config.allowed_projects = vec!["project-a".into()];
    config.product_read_only = read_only;
    let store = Arc::new(SessionStore::open(&dir.join("sessions.sqlite")).unwrap());
    start_server_with_product(
        config,
        clock,
        audit,
        Redactor::new([CANARY]).unwrap(),
        ENROLL_TOKEN.into(),
        None,
        None,
        None,
        tokens,
        Some(store),
    )
    .unwrap()
}

/// Sends one request on a plain connection; returns status, head and body.
fn exchange(
    server: &RunningServer,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> (u16, String, String) {
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: app.local\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("Content-Length: 0\r\n\r\n");
    let text = plain_request(server.address().unwrap(), &request);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap();
    (status, head.to_string(), body.to_string())
}

fn pair(server: &RunningServer) -> (String, Value) {
    let (status, head, body) = exchange(
        server,
        "POST",
        "/api/v1/auth/enroll",
        &[("X-Enrollment-Token", ENROLL_TOKEN)],
    );
    assert_eq!(status, 200, "{body}");
    assert!(head.contains("HttpOnly; SameSite=Strict; Path=/; Max-Age=34560000"));
    let value: Value = serde_json::from_str(&body).unwrap();
    let cookie = format!(
        "{SESSION_COOKIE}={}",
        value["cookie_value"].as_str().unwrap()
    );
    (cookie, value)
}

const SAME_ORIGIN: (&str, &str) = ("Sec-Fetch-Site", "same-origin");

#[test]
fn a_paired_session_survives_restarts_until_revoked_or_idle_for_30_days() {
    let clock = Arc::new(FixedClock::new(NOW));
    let dir = tempfile::tempdir().unwrap();
    let server = start_with_session_store(clock.clone(), dir.path(), false);
    let (cookie, enrolled) = pair(&server);
    server.shutdown();

    // Restart: same token file, same cookie, no new token.
    let server = start_with_session_store(clock.clone(), dir.path(), false);
    let (status, _, body) = exchange(
        &server,
        "GET",
        SESSION_PATH,
        &[("Cookie", &cookie), SAME_ORIGIN],
    );
    assert_eq!(status, 200, "{body}");
    let recovered: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(recovered["csrf_token"], enrolled["csrf_token"]);
    assert_eq!(recovered["session_id"], enrolled["session_id"]);
    assert_eq!(recovered["projects"], json!(["project-a"]));
    // The consumed one-time token pairs nothing after the restart.
    let (status, _, _) = exchange(
        &server,
        "POST",
        "/api/v1/auth/enroll",
        &[("X-Enrollment-Token", ENROLL_TOKEN)],
    );
    assert_eq!(status, 401);

    // Use slides the idle expiry.
    let day = 24 * 60 * 60;
    for elapsed in [29 * day, 58 * day] {
        clock.set(NOW + elapsed);
        let (status, _, _) = exchange(
            &server,
            "GET",
            SESSION_PATH,
            &[("Cookie", &cookie), SAME_ORIGIN],
        );
        assert_eq!(status, 200);
    }
    clock.set(NOW + 58 * day + SESSION_IDLE_TTL_SECONDS);
    let (status, _, _) = exchange(
        &server,
        "GET",
        SESSION_PATH,
        &[("Cookie", &cookie), SAME_ORIGIN],
    );
    assert_eq!(status, 401);
    server.shutdown();
    let bytes = std::fs::read(dir.path().join("sessions.sqlite")).unwrap();
    let raw = cookie.split_once('=').unwrap().1;
    assert!(!bytes.windows(raw.len()).any(|w| w == raw.as_bytes()));
}

#[test]
fn a_consumed_bootstrap_token_stays_dead_when_a_token_store_is_added_later() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FixedClock::new(NOW));
    let server = start_with_session_store(clock.clone(), dir.path(), true);
    pair(&server);
    server.shutdown();
    let tokens = Arc::new(EnrollmentTokenStore::open(&dir.path().join("tokens.sqlite")).unwrap());
    let server = start_with_stores(clock, dir.path(), true, Some(tokens));
    let (status, _, body) = exchange(
        &server,
        "POST",
        "/api/v1/auth/enroll",
        &[("X-Enrollment-Token", ENROLL_TOKEN)],
    );
    assert_eq!(status, 401, "{body}");
    server.shutdown();
}

#[test]
fn a_token_used_while_the_token_store_was_off_is_not_accepted_when_it_returns() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FixedClock::new(NOW));
    let store = || {
        Some(Arc::new(
            EnrollmentTokenStore::open(&dir.path().join("tokens.sqlite")).unwrap(),
        ))
    };
    // Imported as pending, then used without the token store.
    start_with_stores(clock.clone(), dir.path(), true, store()).shutdown();
    let server = start_with_session_store(clock.clone(), dir.path(), true);
    pair(&server);
    server.shutdown();
    let server = start_with_stores(clock, dir.path(), true, store());
    let (status, _, body) = exchange(
        &server,
        "POST",
        "/api/v1/auth/enroll",
        &[("X-Enrollment-Token", ENROLL_TOKEN)],
    );
    assert_eq!(status, 401, "{body}");
    server.shutdown();
}

#[test]
fn only_requests_of_the_own_page_extend_the_idle_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FixedClock::new(NOW));
    let server = start_with_session_store(clock.clone(), dir.path(), true);
    let (cookie, _) = pair(&server);
    let expires = || {
        SessionStore::open(&dir.path().join("sessions.sqlite"))
            .unwrap()
            .list()
            .unwrap()[0]
            .expires_at
    };
    let paired_until = expires();
    clock.set(NOW + 3600);
    for site in ["same-site", "cross-site"] {
        exchange(
            &server,
            "GET",
            SESSION_PATH,
            &[("Cookie", &cookie), ("Sec-Fetch-Site", site)],
        );
        assert_eq!(expires(), paired_until, "{site}");
    }
    let (status, head, _) = exchange(
        &server,
        "GET",
        SESSION_PATH,
        &[("Cookie", &cookie), SAME_ORIGIN],
    );
    assert_eq!(status, 200);
    assert_eq!(expires(), paired_until + 3600);
    // Recovery never replaces the cookie, so a late answer cannot undo a
    // newer pairing.
    assert!(!head.contains("Set-Cookie"), "{head}");
    server.shutdown();
}

#[test]
fn a_restart_for_another_project_narrows_the_stored_scope() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FixedClock::new(NOW));
    let server = start_with_session_store(clock.clone(), dir.path(), true);
    let (cookie, _) = pair(&server);
    server.shutdown();
    rusqlite::Connection::open(dir.path().join("sessions.sqlite"))
        .unwrap()
        .execute(
            "UPDATE device_sessions SET allowed_projects = '[\"project-old\"]'",
            [],
        )
        .unwrap();
    let server = start_with_session_store(clock, dir.path(), true);
    let (status, _, body) = exchange(
        &server,
        "GET",
        SESSION_PATH,
        &[("Cookie", &cookie), SAME_ORIGIN],
    );
    assert_eq!(status, 200);
    assert!(body.contains("\"projects\":[]"), "{body}");
    server.shutdown();
}

#[test]
fn csrf_recovery_refuses_other_sites_and_anonymous_callers() {
    let dir = tempfile::tempdir().unwrap();
    let server = start_with_session_store(Arc::new(FixedClock::new(NOW)), dir.path(), true);
    let (cookie, enrolled) = pair(&server);
    let csrf = enrolled["csrf_token"].as_str().unwrap();
    let cookie = ("Cookie", cookie.as_str());
    for headers in [
        vec![cookie, ("Sec-Fetch-Site", "cross-site")],
        vec![cookie, ("Sec-Fetch-Site", "same-site")],
        vec![cookie, ("Sec-Fetch-Site", "none")],
        // An allowlisted Origin does not override a cross-site marker.
        vec![
            cookie,
            ("Sec-Fetch-Site", "cross-site"),
            ("Origin", "http://app.local"),
        ],
        vec![cookie, ("Origin", "http://evil.test")],
        vec![cookie],
    ] {
        let (status, head, body) = exchange(&server, "GET", SESSION_PATH, &headers);
        assert_eq!(status, 403, "{headers:?}");
        assert!(!body.contains(csrf));
        assert!(!head.to_lowercase().contains("access-control-"));
    }
    let (status, head, body) = exchange(
        &server,
        "GET",
        SESSION_PATH,
        &[cookie, ("Origin", "http://app.local")],
    );
    assert_eq!(status, 200);
    assert!(body.contains(csrf));
    assert!(head.contains("Cache-Control: no-store"));
    assert!(!head.to_lowercase().contains("access-control-"));
    // Unpaired page loads are answered 401 and never lock the peer out.
    for _ in 0..25 {
        let (status, _, body) = exchange(&server, "GET", SESSION_PATH, &[SAME_ORIGIN]);
        assert_eq!(status, 204);
        assert!(body.is_empty());
    }
    server.shutdown();
}

#[test]
fn revocation_also_on_a_read_only_service_stays_after_restart() {
    let clock = Arc::new(FixedClock::new(NOW));
    let dir = tempfile::tempdir().unwrap();
    let server = start_with_session_store(clock.clone(), dir.path(), true);
    let (cookie, enrolled) = pair(&server);
    let session = enrolled["session_id"].as_str().unwrap().to_string();
    let csrf = enrolled["csrf_token"].as_str().unwrap().to_string();
    let body = json!({"session_id": session}).to_string();
    let request = format!(
        "POST /api/v1/auth/revoke-session HTTP/1.1\r\nHost: app.local\r\nOrigin: http://app.local\r\nCookie: {cookie}\r\nX-CSRF-Token: {csrf}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let response = plain_request(server.address().unwrap(), &request);
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    server.shutdown();
    let server = start_with_session_store(clock, dir.path(), true);
    let (status, _, _) = exchange(
        &server,
        "GET",
        SESSION_PATH,
        &[("Cookie", &cookie), SAME_ORIGIN],
    );
    assert_eq!(status, 401);
    server.shutdown();
}
