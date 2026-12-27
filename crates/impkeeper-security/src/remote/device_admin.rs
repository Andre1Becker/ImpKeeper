//! Owner routes for pairing a phone and managing paired devices and worker
//! nodes from the web UI (ADR 0176).

use qrcode::{Color, EcLevel, QrCode};

use super::*;
use crate::enrollment::{is_https_origin, is_project_id, pairing_link};
use crate::enrollment_store::QR_TOKEN_TTL_SECONDS;
use crate::worker_store::WorkerState;

pub(super) const DEVICES_PATH: &str = "/api/v1/admin/devices";
const LINK_PATH: &str = "/api/v1/admin/pairing-link";
const CONFIRM_PATH: &str = "/api/v1/admin/workers/confirm";
pub(super) const WORKER_REVOKE_PATH: &str = "/api/v1/admin/workers/revoke";

/// Rows of each kind in one device list.
const LIST_LIMIT: usize = 100;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkBody {
    project_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerBody {
    worker_id: String,
}

/// The answer of a device-management route, or `None` for any other request.
pub(super) fn route(
    shared: &Shared,
    request: &HttpRequest,
    auth: &AuthOutcome,
) -> Option<HttpResponse> {
    let handler = match (request.method.as_str(), request.path.as_str()) {
        ("GET", DEVICES_PATH) => list,
        ("POST", LINK_PATH) => pairing,
        ("POST", CONFIRM_PATH) => confirm,
        ("POST", WORKER_REVOKE_PATH) => revoke,
        _ => return None,
    };
    let mut response = if auth.session.role != Role::Owner {
        refuse(
            shared,
            request,
            auth,
            403,
            "owner required",
            "owner_required",
        )
    } else if !request.query.is_empty() {
        refuse(shared, request, auth, 400, "invalid_query", "invalid_query")
    } else {
        handler(shared, request, auth)
    };
    response
        .extra_headers
        .push(("Cache-Control".into(), "no-store".into()));
    Some(response)
}

fn refuse(
    shared: &Shared,
    request: &HttpRequest,
    auth: &AuthOutcome,
    status: u16,
    error: &str,
    reason: &str,
) -> HttpResponse {
    shared.audit(
        None,
        &auth.session.device_id,
        AuditAction::BlockedAction,
        &request.path,
        "denied",
        json!({ "reason": reason }),
    );
    HttpResponse::json(status, json!({ "error": error }))
}

/// An audit row that must exist before (and reports after) a change.
fn record(
    shared: &Shared,
    request: &HttpRequest,
    auth: &AuthOutcome,
    action: AuditAction,
    outcome: &str,
    detail: Value,
) -> bool {
    shared
        .audit
        .append(AuditInput {
            project_id: None,
            actor: auth.session.device_id.clone(),
            action,
            target: request.path.clone(),
            outcome: outcome.to_string(),
            detail,
        })
        .is_ok()
}

fn list(shared: &Shared, request: &HttpRequest, auth: &AuthOutcome) -> HttpResponse {
    let now = shared.clock.now_unix_seconds();
    let (Ok(sessions), Ok(workers)) = (shared.sessions.list(), shared.sessions.workers(now)) else {
        return source_unavailable();
    };
    let mut devices: Vec<_> = sessions
        .into_iter()
        .rev()
        .filter(|record| !record.revoked && now < record.expires_at)
        .collect();
    // Newest first, but the asking device leads so truncation never hides it.
    devices.sort_by_key(|record| record.session_id != auth.session.id);
    let workers: Vec<_> = workers
        .into_iter()
        .rev()
        .filter(|worker| matches!(worker.state, WorkerState::Pending | WorkerState::Confirmed))
        .collect();
    let writable = !shared.config.product_read_only;
    let body = json!({
        "devices_truncated": devices.len() > LIST_LIMIT,
        "workers_truncated": workers.len() > LIST_LIMIT,
        "can_pair_phone": writable && shared.enrollment_store.is_some(),
        "can_confirm_workers": writable,
        "devices": devices.iter().take(LIST_LIMIT).map(|record| json!({
            "session_id": record.session_id,
            "name": record.device_name,
            "role": record.role,
            "created_at": record.created_at,
            "expires_at": record.expires_at,
            "current": record.session_id == auth.session.id,
        })).collect::<Vec<_>>(),
        "workers": workers.iter().take(LIST_LIMIT).map(|worker| json!({
            "worker_id": worker.worker_id,
            "name": worker.name,
            "type": worker.kind,
            "source_address": worker.source_address,
            "created_at": worker.created_at,
            "state": worker.state.as_str(),
            "last_status": worker.last_status,
            "last_seen_at": worker.last_seen_at,
        })).collect::<Vec<_>>(),
    });
    shared.audit(
        None,
        &auth.session.device_id,
        AuditAction::RemoteSession,
        &request.path,
        "allowed",
        json!({}),
    );
    HttpResponse::json(200, body)
}

fn pairing(shared: &Shared, request: &HttpRequest, auth: &AuthOutcome) -> HttpResponse {
    let Some(body) = serde_json::from_slice::<LinkBody>(&request.body)
        .ok()
        .filter(|body| is_project_id(&body.project_id))
    else {
        return refuse(shared, request, auth, 400, "invalid_body", "invalid_body");
    };
    // The paired device gets every configured project, so the issuer must hold
    // all of them.
    if !auth.session.allowed_projects.contains(&body.project_id)
        || !shared
            .config
            .allowed_projects
            .iter()
            .all(|project| auth.session.allowed_projects.contains(project))
    {
        return refuse(
            shared,
            request,
            auth,
            403,
            "project not allowed",
            "project_not_allowed",
        );
    }
    // The configured entry the browser named; `Host` is never consulted.
    let requested = request.header("origin").unwrap_or_default();
    let Some(origin) = shared
        .config
        .allowed_origins
        .iter()
        .find(|origin| origin.eq_ignore_ascii_case(requested) && is_https_origin(origin))
    else {
        return refuse(
            shared,
            request,
            auth,
            403,
            "https_origin_required",
            "https_origin_required",
        );
    };
    let Some(store) = &shared.enrollment_store else {
        return refuse(
            shared,
            request,
            auth,
            503,
            "source_unavailable",
            "source_unavailable",
        );
    };
    let Ok(token) = generate_enrollment_token() else {
        return source_unavailable();
    };
    let link = pairing_link(origin, &body.project_id, &token);
    let Ok(code) = QrCode::with_error_correction_level(link.as_bytes(), EcLevel::M) else {
        return source_unavailable();
    };
    let modules: Vec<String> = code
        .to_colors()
        .chunks(code.width())
        .map(|row| {
            row.iter()
                .map(|colour| if *colour == Color::Dark { '1' } else { '0' })
                .collect()
        })
        .collect();
    let now = shared.clock.now_unix_seconds();
    let expires_at = now + QR_TOKEN_TTL_SECONDS;
    let action = AuditAction::Enrollment;
    let detail = json!({ "project_id": body.project_id });
    // Audit before mutation: without an audit row nothing is issued.
    if !record(shared, request, auth, action, "started", detail.clone())
        || store.issue_qr(&token, now, expires_at).is_err()
    {
        return source_unavailable();
    }
    record(shared, request, auth, action, "allowed", detail);
    HttpResponse::json(
        200,
        json!({
            "origin": origin,
            "expires_at": expires_at,
            "expires_in_seconds": QR_TOKEN_TTL_SECONDS,
            "modules": modules,
        }),
    )
}

fn worker_id(request: &HttpRequest) -> Option<String> {
    serde_json::from_slice::<WorkerBody>(&request.body)
        .ok()
        .map(|body| body.worker_id)
        .filter(|id| (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic()))
}

fn confirm(shared: &Shared, request: &HttpRequest, auth: &AuthOutcome) -> HttpResponse {
    let Some(worker_id) = worker_id(request) else {
        return refuse(shared, request, auth, 400, "invalid_body", "invalid_body");
    };
    let action = AuditAction::Enrollment;
    let detail = json!({ "worker_id": worker_id });
    if !record(shared, request, auth, action, "started", detail.clone()) {
        return source_unavailable();
    }
    let now = shared.clock.now_unix_seconds();
    match shared.sessions.confirm_worker(&worker_id, now) {
        Ok(true) => {
            record(shared, request, auth, action, "allowed", detail);
            HttpResponse::json(200, json!({ "confirmed": true }))
        }
        Ok(false) => {
            record(shared, request, auth, action, "denied", detail);
            HttpResponse::json(409, json!({ "error": "not_waiting" }))
        }
        Err(_) => source_unavailable(),
    }
}

/// Removes access only, so it does not depend on the audit log being writable.
fn revoke(shared: &Shared, request: &HttpRequest, auth: &AuthOutcome) -> HttpResponse {
    let Some(worker_id) = worker_id(request) else {
        return refuse(shared, request, auth, 400, "invalid_body", "invalid_body");
    };
    let (status, outcome, body) = match shared.sessions.revoke_worker(&worker_id) {
        Ok(true) => (200, "allowed", json!({ "revoked": true })),
        Ok(false) => (404, "denied", json!({ "error": "worker not found" })),
        Err(_) => return source_unavailable(),
    };
    shared.audit(
        None,
        &auth.session.device_id,
        AuditAction::SessionRevoked,
        &request.path,
        outcome,
        json!({ "worker_id": worker_id }),
    );
    HttpResponse::json(status, body)
}
