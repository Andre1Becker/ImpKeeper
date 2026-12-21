use serde_json::{Value, json};
use synapbench_extensions::approval::*;

fn digest(ch: char) -> String {
    ch.to_string().repeat(64)
}

#[test]
fn operation_labels_and_verification_labels_are_fixed() {
    assert_eq!(EXTENSION_APPROVAL_TOOL, "extension");
    assert_eq!(EXTENSION_APPROVAL_TASK_LABEL, "extension");
    assert_eq!(
        EXTENSION_APPROVAL_OPERATION_REVIEW_PERMISSIONS,
        "extension.review_permissions"
    );
    assert_eq!(EXTENSION_APPROVAL_OPERATION_ACTIVATE, "extension.activate");
    assert_eq!(
        EXTENSION_APPROVAL_OPERATION_DELETE_PROJECT,
        "extension.delete_project"
    );
    assert_eq!(
        EXTENSION_APPROVAL_OPERATION_WRITE_LOCKFILE,
        "extension.write_lockfile"
    );
    assert_eq!(
        EXTENSION_APPROVAL_OPERATION_ROLLBACK_LOCKFILE,
        "extension.rollback_lockfile"
    );
    assert_eq!(
        EXTENSION_APPROVAL_OPERATION_WORKER_RUN,
        "extension.worker_run"
    );
    assert_eq!(
        EXTENSION_APPROVAL_OPERATION_MCP_REGISTER,
        "extension.mcp_register"
    );
    assert_eq!(
        EXTENSION_APPROVAL_OPERATION_MCP_HEALTH,
        "extension.mcp_health"
    );
    assert_eq!(EXTENSION_APPROVAL_OPERATION_MCP_CALL, "extension.mcp_call");
    assert_eq!(
        EXTENSION_APPROVAL_VERIFICATION_LABELS,
        [
            "extension_approval_missing",
            "extension_approval_denied",
            "extension_approval_mismatch",
            "extension_approval_pending",
            "extension_approval_expired",
            "extension_approval_invalidated",
            "extension_approval_consumed",
        ]
    );
}

#[test]
fn every_builder_binds_its_material_fields_deterministically() {
    let permission = digest('a');
    let review = review_approval_binding("alpha", "ext-a", "1.0.0", "project", &permission);
    assert_eq!(
        review.operation,
        EXTENSION_APPROVAL_OPERATION_REVIEW_PERMISSIONS
    );
    assert_eq!(review.target, "ext-a@1.0.0");
    assert_eq!(
        review.parameters,
        json!({
            "extension_id": "ext-a",
            "version": "1.0.0",
            "install_scope": "project",
            "permission_digest": permission,
        })
    );
    assert!(review.credential_scope.is_empty());
    assert_eq!(
        review,
        review_approval_binding("alpha", "ext-a", "1.0.0", "project", &permission)
    );

    let activation = activation_approval_binding(
        "alpha",
        "ext-a",
        "1.0.0",
        "project",
        "agent",
        "agent-1",
        &permission,
    );
    assert_eq!(activation.operation, EXTENSION_APPROVAL_OPERATION_ACTIVATE);
    assert_eq!(
        activation.parameters,
        json!({
            "extension_id": "ext-a",
            "version": "1.0.0",
            "install_scope": "project",
            "scope_kind": "agent",
            "scope_id": "agent-1",
            "permission_digest": permission,
        })
    );

    let deletion = project_deletion_approval_binding("alpha");
    assert_eq!(
        deletion.operation,
        EXTENSION_APPROVAL_OPERATION_DELETE_PROJECT
    );
    assert_eq!(deletion.target, "alpha");
    assert_eq!(deletion.parameters, json!({ "project_id": "alpha" }));

    let write = lockfile_write_approval_binding("alpha", &digest('b'));
    assert_eq!(write.operation, EXTENSION_APPROVAL_OPERATION_WRITE_LOCKFILE);
    assert_eq!(write.target, "extensions.lock");
    assert_eq!(write.parameters, json!({ "revision_digest": digest('b') }));

    let rollback = lockfile_rollback_approval_binding("alpha", 2);
    assert_eq!(
        rollback.operation,
        EXTENSION_APPROVAL_OPERATION_ROLLBACK_LOCKFILE
    );
    assert_eq!(rollback.target, "extensions.lock");
    assert_eq!(rollback.parameters, json!({ "to_revision": 2 }));

    let env = vec!["B_VAR".to_string(), "A_VAR".to_string()];
    let credentials = vec!["z-cred".to_string(), "a-cred".to_string()];
    let config = vec!["timeout".to_string()];
    let worker = worker_run_approval_binding(WorkerRunApprovalInput {
        project_id: "alpha",
        extension_id: "ext-a",
        version: "1.0.0",
        install_scope: "project",
        scope_kind: "project",
        scope_id: "alpha",
        permission_digest: &permission,
        entry_point_kind: "script",
        entry_point_path: "bin/run",
        input_digest: &digest('c'),
        env_names: &env,
        credential_names: &credentials,
        config_keys: &config,
        timeout_seconds: 10,
    });
    assert_eq!(worker.operation, EXTENSION_APPROVAL_OPERATION_WORKER_RUN);
    assert_eq!(worker.target, "ext-a@1.0.0");
    assert_eq!(worker.credential_scope, vec!["a-cred", "z-cred"]);
    let expected_worker = json!({
        "extension_id": "ext-a",
        "version": "1.0.0",
        "install_scope": "project",
        "scope_kind": "project",
        "scope_id": "alpha",
        "permission_digest": permission,
        "entry_point_kind": "script",
        "entry_point_path": "bin/run",
        "input_digest": digest('c'),
        "env_names": ["A_VAR", "B_VAR"],
        "credential_names": ["a-cred", "z-cred"],
        "config_keys": ["timeout"],
        "timeout_seconds": 10,
    });
    assert_eq!(worker.parameters, expected_worker);
    let reversed = worker_run_approval_binding(WorkerRunApprovalInput {
        env_names: &[env[1].clone(), env[0].clone()],
        credential_names: &[credentials[1].clone(), credentials[0].clone()],
        ..WorkerRunApprovalInput {
            project_id: "alpha",
            extension_id: "ext-a",
            version: "1.0.0",
            install_scope: "project",
            scope_kind: "project",
            scope_id: "alpha",
            permission_digest: &permission,
            entry_point_kind: "script",
            entry_point_path: "bin/run",
            input_digest: &digest('c'),
            env_names: &env,
            credential_names: &credentials,
            config_keys: &config,
            timeout_seconds: 10,
        }
    });
    assert_eq!(reversed, worker);

    let register = mcp_register_approval_binding(McpRegisterApprovalInput {
        project_id: "alpha",
        extension_id: "ext-a",
        version: "1.0.0",
        install_scope: "project",
        server_id: "ext-a",
        transport_kind: "stdio",
        transport_ref: "fixture-mcp",
        timeout_seconds: 10,
    });
    assert_eq!(
        register.operation,
        EXTENSION_APPROVAL_OPERATION_MCP_REGISTER
    );
    assert_eq!(register.target, "ext-a@1.0.0");

    let health = mcp_health_approval_binding(McpAccessApprovalInput {
        project_id: "alpha",
        extension_id: "ext-a",
        version: "1.0.0",
        install_scope: "project",
        permission_digest: &permission,
        server_id: "ext-a",
        transport_kind: "stdio",
        transport_ref: "fixture-mcp",
        timeout_seconds: 10,
    });
    assert_eq!(health.operation, EXTENSION_APPROVAL_OPERATION_MCP_HEALTH);
    assert_eq!(health.target, "ext-a");
    assert!(
        !health
            .parameters
            .as_object()
            .unwrap()
            .contains_key("tool_name")
    );

    let call = mcp_call_approval_binding(McpCallApprovalInput {
        project_id: "alpha",
        extension_id: "ext-a",
        version: "1.0.0",
        install_scope: "project",
        permission_digest: &permission,
        server_id: "ext-a",
        transport_kind: "stdio",
        transport_ref: "fixture-mcp",
        timeout_seconds: 10,
        tool_name: "report_lookup",
        arguments_digest: &digest('d'),
    });
    assert_eq!(call.operation, EXTENSION_APPROVAL_OPERATION_MCP_CALL);
    assert_eq!(call.target, "ext-a");
    let call_params: &Value = &call.parameters;
    assert_eq!(call_params["tool_name"], json!("report_lookup"));
    assert_eq!(call_params["arguments_digest"], json!(digest('d')));
    assert_ne!(call, health);
    assert_ne!(
        health,
        mcp_health_approval_binding(McpAccessApprovalInput {
            permission_digest: &digest('e'),
            ..McpAccessApprovalInput {
                project_id: "alpha",
                extension_id: "ext-a",
                version: "1.0.0",
                install_scope: "project",
                permission_digest: &permission,
                server_id: "ext-a",
                transport_kind: "stdio",
                transport_ref: "fixture-mcp",
                timeout_seconds: 10,
            }
        })
    );
}
