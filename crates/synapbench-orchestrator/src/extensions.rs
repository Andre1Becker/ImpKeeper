//! WP09 slice 1 orchestrator wrappers over the extension registry: package
//! install as `installed_disabled`, permission review, scoped activation of
//! declarative skills, deactivation and revocation, the metadata-only lazy
//! catalog, the instruction loader, the exposure projection, the append-only
//! audit listing and project deletion. Every call is explicit trusted-host
//! work; no task, authority, spending or lease state changes. Version-3
//! worker and MCP calls are the only paths that cross the WP04 process-worker
//! and MCP client boundaries; package code is never loaded into this process.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_extensions::{
    CatalogEntry, CatalogFilter, ExposureProjection, FileEntry, ScopeContext,
};
use synapbench_runtime::mcp::{
    EndpointIdentity, HttpPost, McpClient, McpClientSpec, McpError, McpServerIdentity,
    McpTransportSpec,
};
use synapbench_runtime::{ProcessSpec, WorkerOutcome, run_process_worker};
use synapbench_security::broker::{Broker, CredentialState};
use synapbench_storage::{
    ExtensionActivationRecord, ExtensionActivationRequest, ExtensionAuditRecord,
    ExtensionBlockOutcome, ExtensionBlockRecord, ExtensionBlockRequest, ExtensionCacheEntryRecord,
    ExtensionCacheOutcome, ExtensionDeletionOutcome, ExtensionInstallOutcome,
    ExtensionInstallRecord, ExtensionInstallRequest, ExtensionInstructions, ExtensionKey,
    ExtensionLockRevisionRecord, ExtensionLockWriteOutcome, ExtensionLockfileRequest,
    ExtensionMcpAccessRequest, ExtensionMcpCallCompletion, ExtensionMcpCallRecord,
    ExtensionMcpCallRequest, ExtensionMcpHealthCompletion, ExtensionMcpHealthRecord,
    ExtensionMcpPlan, ExtensionMcpRegisterRequest, ExtensionMcpServerRecord,
    ExtensionProjectDeletion, ExtensionReproduceOutcome, ExtensionReproduceRequest,
    ExtensionReviewRecord, ExtensionReviewRequest, ExtensionRollbackOutcome,
    ExtensionRollbackRequest, ExtensionScopeChange, ExtensionUpdateCheckOutcome,
    ExtensionUpdateCheckRequest, ExtensionUpdateNotificationRecord, ExtensionUpdatePreview,
    ExtensionUpdatePreviewRequest, ExtensionWorkerCompletion, ExtensionWorkerRequest,
    ExtensionWorkerRunRecord, StorageError,
};

use crate::{Orchestrator, OrchestratorError};

impl Orchestrator {
    pub fn install_extension_package(
        &mut self,
        request: &ExtensionInstallRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionInstallOutcome, OrchestratorError> {
        Ok(self
            .db
            .install_extension_package(request, clock, redactor)?)
    }

    pub fn get_extension_install(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<ExtensionInstallRecord, OrchestratorError> {
        Ok(self.db.get_extension_install(project_id, key)?)
    }

    pub fn list_extension_installs(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionInstallRecord>, OrchestratorError> {
        Ok(self.db.list_extension_installs(project_id, limit)?)
    }

    pub fn list_extension_files(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<Vec<FileEntry>, OrchestratorError> {
        Ok(self.db.list_extension_files(project_id, key)?)
    }

    pub fn review_extension_permissions(
        &mut self,
        request: &ExtensionReviewRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionReviewRecord, OrchestratorError> {
        Ok(self
            .db
            .review_extension_permissions(request, clock, redactor)?)
    }

    pub fn get_extension_review(
        &self,
        project_id: &str,
        key: &ExtensionKey<'_>,
    ) -> Result<Option<ExtensionReviewRecord>, OrchestratorError> {
        Ok(self.db.get_extension_review(project_id, key)?)
    }

    pub fn activate_extension(
        &mut self,
        request: &ExtensionActivationRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, OrchestratorError> {
        Ok(self.db.activate_extension(request, clock, redactor)?)
    }

    pub fn deactivate_extension(
        &mut self,
        change: &ExtensionScopeChange<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, OrchestratorError> {
        Ok(self.db.deactivate_extension(change, clock, redactor)?)
    }

    pub fn revoke_extension(
        &mut self,
        change: &ExtensionScopeChange<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionActivationRecord, OrchestratorError> {
        Ok(self.db.revoke_extension(change, clock, redactor)?)
    }

    pub fn list_extension_activations(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionActivationRecord>, OrchestratorError> {
        Ok(self.db.list_extension_activations(project_id, limit)?)
    }

    pub fn list_extension_catalog(
        &self,
        context: &ScopeContext,
        filter: &CatalogFilter,
    ) -> Result<Vec<CatalogEntry>, OrchestratorError> {
        Ok(self.db.list_extension_catalog(context, filter)?)
    }

    pub fn extension_exposure(
        &self,
        context: &ScopeContext,
        filter: &CatalogFilter,
    ) -> Result<ExposureProjection, OrchestratorError> {
        Ok(self.db.extension_exposure(context, filter)?)
    }

    pub fn load_extension_instructions(
        &mut self,
        context: &ScopeContext,
        key: &ExtensionKey<'_>,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionInstructions, OrchestratorError> {
        Ok(self
            .db
            .load_extension_instructions(context, key, actor, clock, redactor)?)
    }

    pub fn list_extension_audit(
        &self,
        project_id: &str,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionAuditRecord>, OrchestratorError> {
        Ok(self.db.list_extension_audit(project_id, after_seq, limit)?)
    }

    pub fn list_extension_host_audit(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<ExtensionAuditRecord>, OrchestratorError> {
        Ok(self.db.list_extension_host_audit(after_seq, limit)?)
    }

    pub fn has_extension_schema(&self) -> Result<bool, OrchestratorError> {
        Ok(self.db.has_extension_schema()?)
    }

    pub fn delete_project_extensions(
        &mut self,
        request: &ExtensionProjectDeletion<'_>,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionDeletionOutcome, OrchestratorError> {
        Ok(self.db.delete_project_extensions(request, redactor)?)
    }

    pub fn cache_extension_package(
        &mut self,
        snapshot: &synapbench_extensions::PackageSnapshot,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionCacheOutcome, OrchestratorError> {
        Ok(self
            .db
            .cache_extension_package(snapshot, actor, clock, redactor)?)
    }

    pub fn get_extension_cache_entry(
        &self,
        extension_id: &str,
        version: &str,
        integrity_digest: &str,
    ) -> Result<Option<ExtensionCacheEntryRecord>, OrchestratorError> {
        Ok(self
            .db
            .get_extension_cache_entry(extension_id, version, integrity_digest)?)
    }

    pub fn list_extension_cache_entries(
        &self,
        limit: u32,
    ) -> Result<Vec<ExtensionCacheEntryRecord>, OrchestratorError> {
        Ok(self.db.list_extension_cache_entries(limit)?)
    }

    pub fn write_extension_lockfile(
        &mut self,
        request: &ExtensionLockfileRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionLockWriteOutcome, OrchestratorError> {
        Ok(self.db.write_extension_lockfile(request, clock, redactor)?)
    }

    pub fn get_extension_lockfile(
        &self,
        project_id: &str,
    ) -> Result<Option<ExtensionLockRevisionRecord>, OrchestratorError> {
        Ok(self.db.get_extension_lockfile(project_id)?)
    }

    pub fn list_extension_lock_revisions(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionLockRevisionRecord>, OrchestratorError> {
        Ok(self.db.list_extension_lock_revisions(project_id, limit)?)
    }

    pub fn reproduce_extension_lockfile(
        &mut self,
        request: &ExtensionReproduceRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionReproduceOutcome, OrchestratorError> {
        Ok(self
            .db
            .reproduce_extension_lockfile(request, clock, redactor)?)
    }

    pub fn block_extension_version(
        &mut self,
        request: &ExtensionBlockRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionBlockOutcome, OrchestratorError> {
        Ok(self.db.block_extension_version(request, clock, redactor)?)
    }

    pub fn list_extension_blocks(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionBlockRecord>, OrchestratorError> {
        Ok(self.db.list_extension_blocks(project_id, limit)?)
    }

    pub fn preview_extension_update(
        &self,
        request: &ExtensionUpdatePreviewRequest<'_>,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionUpdatePreview, OrchestratorError> {
        Ok(self.db.preview_extension_update(request, redactor)?)
    }

    pub fn check_extension_updates(
        &mut self,
        request: &ExtensionUpdateCheckRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionUpdateCheckOutcome, OrchestratorError> {
        Ok(self.db.check_extension_updates(request, clock, redactor)?)
    }

    pub fn list_extension_update_notifications(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionUpdateNotificationRecord>, OrchestratorError> {
        Ok(self
            .db
            .list_extension_update_notifications(project_id, limit)?)
    }

    pub fn rollback_extension_lockfile(
        &mut self,
        request: &ExtensionRollbackRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionRollbackOutcome, OrchestratorError> {
        Ok(self
            .db
            .rollback_extension_lockfile(request, clock, redactor)?)
    }

    pub fn get_extension_worker_run(
        &self,
        project_id: &str,
        run_seq: i64,
    ) -> Result<ExtensionWorkerRunRecord, OrchestratorError> {
        Ok(self.db.get_extension_worker_run(project_id, run_seq)?)
    }

    pub fn list_extension_worker_runs(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionWorkerRunRecord>, OrchestratorError> {
        Ok(self.db.list_extension_worker_runs(project_id, limit)?)
    }

    pub fn register_extension_mcp_server(
        &mut self,
        request: &ExtensionMcpRegisterRequest<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionMcpServerRecord, OrchestratorError> {
        Ok(self
            .db
            .register_extension_mcp_server(request, clock, redactor)?)
    }

    pub fn get_extension_mcp_server(
        &self,
        project_id: &str,
        server_id: &str,
    ) -> Result<Option<ExtensionMcpServerRecord>, OrchestratorError> {
        Ok(self.db.get_extension_mcp_server(project_id, server_id)?)
    }

    pub fn list_extension_mcp_servers(
        &self,
        project_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionMcpServerRecord>, OrchestratorError> {
        Ok(self.db.list_extension_mcp_servers(project_id, limit)?)
    }

    pub fn disconnect_extension_mcp_server(
        &mut self,
        project_id: &str,
        server_id: &str,
        actor: &str,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionMcpServerRecord, OrchestratorError> {
        Ok(self
            .db
            .disconnect_extension_mcp_server(project_id, server_id, actor, clock, redactor)?)
    }

    pub fn list_extension_mcp_health_checks(
        &self,
        project_id: &str,
        server_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionMcpHealthRecord>, OrchestratorError> {
        Ok(self
            .db
            .list_extension_mcp_health_checks(project_id, server_id, limit)?)
    }

    pub fn list_extension_mcp_calls(
        &self,
        project_id: &str,
        server_id: &str,
        limit: u32,
    ) -> Result<Vec<ExtensionMcpCallRecord>, OrchestratorError> {
        Ok(self
            .db
            .list_extension_mcp_calls(project_id, server_id, limit)?)
    }

    /// Runs one executable extension worker through the WP04 supervised
    /// process-worker boundary. Validation errors fail closed without a run
    /// row; every supervised outcome (including credential waits, timeout,
    /// cancellation and failure) is recorded as one durable run row.
    #[allow(clippy::too_many_arguments)]
    pub fn run_extension_worker(
        &mut self,
        request: &ExtensionWorkerRequest<'_>,
        project_root: &Path,
        worker_program: &Path,
        broker: Option<&Broker>,
        cancelled: Option<&dyn Fn() -> bool>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkerRunRecord, OrchestratorError> {
        let plan = self
            .db
            .prepare_extension_worker_run(request, clock, redactor)?;
        let is_cancelled = || cancelled.is_some_and(|check| check());
        for name in &plan.credential_names {
            let state = broker
                .map(|broker| broker.credential_state(&plan.project_id, name))
                .unwrap_or(CredentialState::Unavailable);
            match state {
                CredentialState::Available => {
                    let now = clock.now_unix_seconds();
                    let granted = broker.is_some_and(|broker| {
                        broker.list_grants().iter().any(|grant| {
                            grant.project_id == plan.project_id
                                && grant.credential_ref == *name
                                && !grant.revoked
                                && !grant.consumed
                                && grant.expires_at.is_none_or(|expires| expires > now)
                        })
                    });
                    if !granted {
                        return self.record_worker_outcome(
                            &plan,
                            "denied",
                            "credential_denied",
                            false,
                            false,
                            ("", 0),
                            clock,
                            redactor,
                        );
                    }
                }
                CredentialState::Locked => {
                    return self.record_worker_outcome(
                        &plan,
                        "waiting",
                        "credential_locked",
                        false,
                        false,
                        ("", 0),
                        clock,
                        redactor,
                    );
                }
                CredentialState::Unavailable => {
                    return self.record_worker_outcome(
                        &plan,
                        "denied",
                        "credential_unavailable",
                        false,
                        false,
                        ("", 0),
                        clock,
                        redactor,
                    );
                }
            }
        }
        if is_cancelled() {
            return self.record_worker_outcome(
                &plan,
                "cancelled",
                "worker_cancelled",
                false,
                false,
                ("", 0),
                clock,
                redactor,
            );
        }
        let deadline = clock
            .now_unix_seconds()
            .saturating_add(i64::from(plan.timeout_seconds));
        let spec = ProcessSpec {
            program: worker_program.to_path_buf(),
            args: vec![
                OsString::from("--profile"),
                OsString::from("plugin"),
                OsString::from("--project-root"),
                project_root.as_os_str().to_os_string(),
                OsString::from("--payload"),
                OsString::from(plan.payload_json.clone()),
            ],
            current_dir: Some(project_root.to_path_buf()),
            on_spawned: None,
            on_started: None,
        };
        let run = run_process_worker(Some(deadline), Some(clock), &is_cancelled, spec);
        let (outcome, reason, digest, size) = match run.outcome {
            WorkerOutcome::Ready => {
                let bytes = run.bytes.unwrap_or_default();
                let digest = synapbench_extensions::content_sha256(&bytes);
                let valid = serde_json::from_slice::<serde_json::Value>(&bytes)
                    .map(|value| {
                        value.is_object()
                            && value.get("tag").and_then(|tag| tag.as_str())
                                == Some("synapbench-extension-worker-v1")
                    })
                    .unwrap_or(false);
                let size = u32::try_from(bytes.len()).unwrap_or(0);
                if valid {
                    ("ok", "ok", digest, size)
                } else {
                    ("failed", "worker_output_invalid", digest, size)
                }
            }
            WorkerOutcome::TimedOut => ("timeout", "worker_timeout", String::new(), 0),
            WorkerOutcome::Cancelled => ("cancelled", "worker_cancelled", String::new(), 0),
            WorkerOutcome::Unavailable => {
                if run.worker_started || run.worker_stopped {
                    ("failed", "worker_failed", String::new(), 0)
                } else {
                    ("failed", "worker_unavailable", String::new(), 0)
                }
            }
        };
        self.record_worker_outcome(
            &plan,
            outcome,
            reason,
            run.worker_started,
            run.worker_stopped,
            (&digest, size),
            clock,
            redactor,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn record_worker_outcome(
        &mut self,
        plan: &synapbench_storage::ExtensionWorkerPlan,
        outcome: &str,
        reason: &str,
        worker_started: bool,
        worker_stopped: bool,
        output: (&str, u32),
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionWorkerRunRecord, OrchestratorError> {
        let completion = ExtensionWorkerCompletion {
            outcome,
            reason,
            worker_started,
            worker_stopped,
            output_digest: output.0,
            output_size: output.1,
        };
        Ok(self
            .db
            .finish_extension_worker_run(plan, &completion, clock, redactor)?)
    }

    /// Lazily connects the explicitly named registered MCP server through the
    /// WP04 MCP client boundary, discovers its features and records the health
    /// outcome. No other server is contacted.
    #[allow(clippy::too_many_arguments)]
    pub fn check_extension_mcp_health(
        &mut self,
        request: &ExtensionMcpAccessRequest<'_>,
        transport: ExtensionMcpTransport<'_>,
        cancelled: Option<&dyn Fn() -> bool>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionMcpHealthRecord, OrchestratorError> {
        let plan = self
            .db
            .prepare_extension_mcp_health(request, clock, redactor)?;
        if !transport_matches(&plan, &transport) {
            return Err(StorageError::Extension("extension_mcp_transport").into());
        }
        let is_cancelled = || cancelled.is_some_and(|check| check());
        let deadline = Some(
            clock
                .now_unix_seconds()
                .saturating_add(i64::from(plan.timeout_seconds)),
        );
        let result = match build_mcp_client(&plan, transport) {
            Ok(mut client) => {
                let outcome = client
                    .connect_and_discover(deadline, Some(clock), &is_cancelled)
                    .and_then(|_| client.discover_features(deadline, Some(clock), &is_cancelled));
                let _shutdown = client.shutdown();
                outcome
            }
            Err(error) => Err(error),
        };
        let (outcome, reason, connected, tools_count) = match result {
            Ok(discovery) if discovery.tools.len() <= 32 => {
                ("ok", "ok", true, discovery.tools.len() as u32)
            }
            Ok(_) => ("failed", "mcp_schema_invalid", false, 0),
            Err(error) => {
                let (outcome, reason) = mcp_failure_label(error);
                (outcome, reason, false, 0)
            }
        };
        let completion = ExtensionMcpHealthCompletion {
            outcome,
            reason,
            connected,
            tools_count,
        };
        Ok(self
            .db
            .finish_extension_mcp_health(&plan, &completion, clock, redactor)?)
    }

    /// Lazily connects only the registered MCP server named in the request,
    /// discovers and calls one tool, and records the bounded output digest and
    /// size without storing the output body.
    #[allow(clippy::too_many_arguments)]
    pub fn call_extension_mcp_tool(
        &mut self,
        request: &ExtensionMcpCallRequest<'_>,
        transport: ExtensionMcpTransport<'_>,
        cancelled: Option<&dyn Fn() -> bool>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<ExtensionMcpCallRecord, OrchestratorError> {
        let plan = self
            .db
            .prepare_extension_mcp_call(request, clock, redactor)?;
        if !transport_matches(&plan, &transport) {
            return Err(StorageError::Extension("extension_mcp_transport").into());
        }
        let arguments: serde_json::Value = serde_json::from_str(&plan.arguments_json)
            .map_err(|_| StorageError::Extension("extension_mcp_arguments"))?;
        let is_cancelled = || cancelled.is_some_and(|check| check());
        let deadline = Some(
            clock
                .now_unix_seconds()
                .saturating_add(i64::from(plan.timeout_seconds)),
        );
        let result = match build_mcp_client(&plan, transport) {
            Ok(mut client) => {
                let outcome = client
                    .connect_and_discover(deadline, Some(clock), &is_cancelled)
                    .and_then(|_| client.discover_features(deadline, Some(clock), &is_cancelled))
                    .and_then(|_| {
                        client.call_tool(
                            &plan.tool_name,
                            arguments,
                            deadline,
                            Some(clock),
                            &is_cancelled,
                        )
                    });
                let _shutdown = client.shutdown();
                outcome
            }
            Err(error) => Err(error),
        };
        let (outcome, reason, is_error, digest, size) = match result {
            Ok(result) => {
                let digest = synapbench_extensions::content_sha256(result.text.as_bytes());
                let size = u32::try_from(result.text.len()).unwrap_or(0);
                if result.is_error {
                    ("tool_error", "tool_error", true, digest, size)
                } else {
                    ("ok", "ok", false, digest, size)
                }
            }
            Err(error) => {
                let (outcome, reason) = mcp_failure_label(error);
                (outcome, reason, false, String::new(), 0)
            }
        };
        let completion = ExtensionMcpCallCompletion {
            outcome,
            reason,
            is_error,
            output_digest: &digest,
            output_size: size,
        };
        Ok(self
            .db
            .finish_extension_mcp_call(&plan, &completion, clock, redactor)?)
    }
}

/// Host-selected MCP transport passed to the orchestrator. `stdio` binds the
/// registered `transport_ref` token to the program file name; `streamable_http`
/// binds it to the loopback endpoint identity.
pub enum ExtensionMcpTransport<'a> {
    Stdio {
        program: PathBuf,
        args: Vec<OsString>,
    },
    Http {
        endpoint: EndpointIdentity,
        post: HttpPost<'a>,
    },
}

fn transport_matches(plan: &ExtensionMcpPlan, transport: &ExtensionMcpTransport<'_>) -> bool {
    match (plan.transport_kind.as_str(), transport) {
        ("stdio", ExtensionMcpTransport::Stdio { program, .. }) => {
            program.file_name().and_then(|name| name.to_str()) == Some(plan.transport_ref.as_str())
        }
        ("streamable_http", ExtensionMcpTransport::Http { endpoint, .. }) => {
            endpoint.resolved_ip == "127.0.0.1"
                && format!(
                    "http://{}:{}{}",
                    endpoint.host, endpoint.port, endpoint.path
                ) == plan.transport_ref
        }
        _ => false,
    }
}

fn build_mcp_client<'a>(
    plan: &ExtensionMcpPlan,
    transport: ExtensionMcpTransport<'a>,
) -> Result<McpClient<'a>, McpError> {
    match transport {
        ExtensionMcpTransport::Stdio { program, args } => {
            let spec = McpClientSpec {
                server_id: plan.server_id.clone(),
                transport: McpTransportSpec::Stdio {
                    program: program.clone(),
                    args,
                },
                identity: McpServerIdentity::StdioProcess { program },
            };
            McpClient::new(spec, None)
        }
        ExtensionMcpTransport::Http { endpoint, post } => {
            let spec = McpClientSpec {
                server_id: plan.server_id.clone(),
                transport: McpTransportSpec::StreamableHttp {
                    endpoint: endpoint.clone(),
                },
                identity: McpServerIdentity::HttpEndpoint(endpoint),
            };
            McpClient::new(spec, Some(post))
        }
    }
}

fn mcp_failure_label(error: McpError) -> (&'static str, &'static str) {
    match error {
        McpError::Timeout => ("timeout", "mcp_timeout"),
        McpError::Cancelled => ("cancelled", "mcp_cancelled"),
        McpError::VersionUnsupported => ("failed", "mcp_version_unsupported"),
        McpError::IdentityMismatch => ("failed", "mcp_identity_mismatch"),
        McpError::SchemaRejected | McpError::InvalidResponse | McpError::Oversize => {
            ("failed", "mcp_schema_invalid")
        }
        McpError::UnknownTool => ("failed", "mcp_failed"),
        McpError::TransportUnavailable | McpError::ServingDisabled => {
            ("unavailable", "mcp_unavailable")
        }
        McpError::CredentialDenied | McpError::WaitingLocked => ("denied", "mcp_denied"),
    }
}
