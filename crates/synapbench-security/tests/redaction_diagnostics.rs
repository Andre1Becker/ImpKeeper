use serde_json::json;
use synapbench_core::redaction::Redactor;
use synapbench_security::scanner::{
    SecretScanner, build_diagnostic_bundle, install_redacting_panic_hook,
    last_sanitized_panic_message,
};

const CANARY: &str = "CANARY_SECRET_B_9C4E";

#[test]
fn forced_panic_and_diagnostic_bundle_redact_canary() {
    install_redacting_panic_hook(Redactor::new([CANARY]).unwrap());
    let result = std::panic::catch_unwind(|| {
        panic!("forced trace with authorization: Bearer {CANARY}");
    });
    assert!(result.is_err());
    let message = last_sanitized_panic_message().expect("panic hook ran");
    assert!(!message.contains(CANARY), "panic trace leaked: {message}");
    assert!(message.contains("[REDACTED]"));

    let redactor = Redactor::new([CANARY]).unwrap();
    let scanner = SecretScanner::new([CANARY]).unwrap();
    let bundle = build_diagnostic_bundle(
        &[
            (
                "provider_auth_header",
                &format!("Authorization: Bearer {CANARY}"),
            ),
            ("prompt", &format!("tool output token {CANARY}")),
            ("environment", &format!("SYNAPBENCH_KEY={CANARY}")),
            ("panic_trace", &message),
        ],
        &redactor,
        &scanner,
    )
    .unwrap();
    let text = String::from_utf8(bundle.clone()).unwrap();
    assert!(!text.contains(CANARY));
    assert!(!scanner.scan_bytes(&bundle));

    // Fail closed: a redactor that leaves the secret returns ScannerError.
    let identity = Redactor::empty();
    assert!(build_diagnostic_bundle(&[("prompt", CANARY)], &identity, &scanner).is_err());

    // Prompt/tool output payloads are redacted before persistence too.
    let payload = json!({"tool_output": format!("secret={CANARY}")});
    let redacted = redactor.redact_json(&payload).unwrap();
    assert!(!redacted.to_string().contains(CANARY));
}
