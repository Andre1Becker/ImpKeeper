use std::sync::atomic::{AtomicI64, Ordering};

use impkeeper_core::clock::Clock;
use impkeeper_core::live::{BillingAmount, LiveRouteKey, LiveRouteRule, RouteBillingMode};
use impkeeper_core::quota::{
    MIN_PLAN_QUOTA_PROBE_INTERVAL_SECONDS, PlanQuotaProbePolicy, QuotaLabel, QuotaWindow,
};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_providers::quota_probe::{
    PROBE_HTTP_STATUS_FAILURE_LABEL, PROBE_TRANSPORT_FAILURE_LABEL, PlanQuotaProbeInvocation,
    PlanQuotaProbeLedger, PlanQuotaReading, plan_quota_usage_request, probe_plan_quota_usage,
};
use impkeeper_providers::quota_usage::{
    MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES, PlanQuotaUsageError, PlanQuotaUsageObservation,
    parse_subscription_quota_usage,
};
use impkeeper_providers::subscription::{
    ANTHROPIC_USAGE_BETA, ANTHROPIC_VERSION, CLAUDE_CODE_USER_AGENT, SubscriptionError,
    SubscriptionRoute, base64url_encode,
};
use impkeeper_providers::transport::{FixtureHttpTransport, Transport, TransportError};

const PROBE_NOW: i64 = 1_767_225_600;
const PROBE_CANARY: &str = "CANARY_QUOTA_PROBE_WP03_C4";

fn parse(route: SubscriptionRoute, payload: &str) -> Vec<PlanQuotaUsageObservation> {
    parse_subscription_quota_usage(route, payload).expect("valid fixture payload")
}

fn error_label(route: SubscriptionRoute, payload: &str) -> &'static str {
    parse_subscription_quota_usage(route, payload)
        .expect_err("payload must fail closed")
        .label()
}

fn assert_observation(
    observation: &PlanQuotaUsageObservation,
    route: SubscriptionRoute,
    window: QuotaWindow,
    window_label: &str,
    used_value: u64,
    reset_at: Option<i64>,
) {
    assert_eq!(observation.route, route);
    assert_eq!(observation.window, window);
    assert_eq!(observation.window_label, window_label);
    assert_eq!(observation.label, QuotaLabel::Reported);
    assert_eq!(observation.limit_value, 10_000);
    assert_eq!(observation.used_value, used_value);
    assert_eq!(observation.reset_at, reset_at);
}

#[test]
fn openai_primary_and_secondary_windows_map_to_session_and_weekly() {
    let payload = r#"{
        "plan_type":"chatgptproplan",
        "rate_limit":{
            "limit_reached":false,
            "primary_window":{"used_percent":45,"limit_window_seconds":18000,"reset_at":1763300000},
            "secondary_window":{"used_percent":20,"limit_window_seconds":604800,"reset_at":1763800000}
        },
        "credits":{"has_credits":true,"balance":"50.00"}
    }"#;
    let observations = parse(SubscriptionRoute::OpenAiCodex, payload);
    assert_eq!(observations.len(), 2);
    assert_observation(
        &observations[0],
        SubscriptionRoute::OpenAiCodex,
        QuotaWindow::Session,
        "5h",
        4_500,
        Some(1_763_300_000),
    );
    assert_observation(
        &observations[1],
        SubscriptionRoute::OpenAiCodex,
        QuotaWindow::Weekly,
        "Weekly",
        2_000,
        Some(1_763_800_000),
    );
}

#[test]
fn openai_accepts_team_weekly_primary_and_percent_left_alias() {
    let weekly = r#"{"rate_limit":{"primary_window":{"used_percent":1,"limit_window_seconds":604800,"reset_at":1785260773},"secondary_window":null}}"#;
    let observations = parse(SubscriptionRoute::OpenAiCodex, weekly);
    assert_eq!(observations.len(), 1);
    assert_observation(
        &observations[0],
        SubscriptionRoute::OpenAiCodex,
        QuotaWindow::Weekly,
        "Weekly",
        100,
        Some(1_785_260_773),
    );

    let left = r#"{"rate_limits":{"primary_window":{"percent_left":73.4,"limit_window_seconds":18000,"reset_time_ms":1716393600000}}}"#;
    let observations = parse(SubscriptionRoute::OpenAiCodex, left);
    assert_eq!(observations.len(), 1);
    assert_observation(
        &observations[0],
        SubscriptionRoute::OpenAiCodex,
        QuotaWindow::Session,
        "5h",
        2_660,
        Some(1_716_393_600),
    );
    // An absent reset stays absent and is never invented.
    let no_reset =
        r#"{"rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":18000}}}"#;
    let observations = parse(SubscriptionRoute::OpenAiCodex, no_reset);
    assert_eq!(observations[0].reset_at, None);
}

#[test]
fn openai_accepts_iso_reset_text() {
    let payload = r#"{"rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":18000,"reset_at":"2026-11-22T10:44:00Z"}}}"#;
    let observations = parse(SubscriptionRoute::OpenAiCodex, payload);
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].reset_at, Some(1_795_344_240));
    assert_eq!(observations[0].used_value, 500);
}

#[test]
fn anthropic_five_hour_and_seven_day_windows_map_to_session_and_weekly() {
    let payload = r#"{
        "five_hour":{"utilization":78.0,"resets_at":"2026-11-16T18:00:00Z"},
        "seven_day":{"utilization":13.0,"resets_at":"2026-11-23T10:00:00Z"},
        "seven_day_opus":null
    }"#;
    let observations = parse(SubscriptionRoute::AnthropicClaudeCode, payload);
    assert_eq!(observations.len(), 2);
    assert_observation(
        &observations[0],
        SubscriptionRoute::AnthropicClaudeCode,
        QuotaWindow::Session,
        "5h",
        7_800,
        Some(1_794_852_000),
    );
    assert_observation(
        &observations[1],
        SubscriptionRoute::AnthropicClaudeCode,
        QuotaWindow::Weekly,
        "Weekly",
        1_300,
        Some(1_795_428_000),
    );
}

#[test]
fn anthropic_validates_scoped_limits_but_records_only_core_windows() {
    let payload = r#"{
        "five_hour":{"utilization":8,"resets_at":"2026-11-16T13:50:00Z"},
        "seven_day":{"utilization":100,"resets_at":"2026-11-21T07:00:00Z"},
        "seven_day_oauth_apps":{"utilization":3,"resets_at":"2026-11-21T07:00:00Z"},
        "limits":[{"kind":"weekly_scoped","percent":0,
                   "scope":{"model":{"display_name":"Fable","id":"claude-fable-1"}},
                   "resets_at":1763800000}]
    }"#;
    let observations = parse(SubscriptionRoute::AnthropicClaudeCode, payload);
    assert_eq!(observations.len(), 2);
    assert_observation(
        &observations[0],
        SubscriptionRoute::AnthropicClaudeCode,
        QuotaWindow::Session,
        "5h",
        800,
        Some(1_794_837_000),
    );
    assert_observation(
        &observations[1],
        SubscriptionRoute::AnthropicClaudeCode,
        QuotaWindow::Weekly,
        "Weekly",
        10_000,
        Some(1_795_244_400),
    );
    // `percent` alias preserves sub-1 % precision in hundredths of a percent.
    let alias = r#"{"five_hour":{"percent":0.2,"resets_at":null}}"#;
    let observations = parse(SubscriptionRoute::AnthropicClaudeCode, alias);
    assert_eq!(observations.len(), 1);
    assert_observation(
        &observations[0],
        SubscriptionRoute::AnthropicClaudeCode,
        QuotaWindow::Session,
        "5h",
        20,
        None,
    );
}

#[test]
fn gemini_summary_groups_and_wrapped_flat_buckets_parse_in_window_order() {
    let groups = r#"{
        "groups":[{
            "displayName":"Gemini Models",
            "description":"Gemini 4 Pool",
            "buckets":[
                {"bucketId":"gemini-weekly","remaining":{"remainingFraction":0.85,"resetTime":"2026-12-01T00:00:00Z"}},
                {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.70,"resetTime":"2026-11-25T23:00:00Z"}}
            ]
        }]
    }"#;
    let observations = parse(SubscriptionRoute::GeminiAntigravity, groups);
    assert_eq!(observations.len(), 2);
    assert_observation(
        &observations[0],
        SubscriptionRoute::GeminiAntigravity,
        QuotaWindow::Session,
        "5h",
        3_000,
        Some(1_795_647_600),
    );
    assert_observation(
        &observations[1],
        SubscriptionRoute::GeminiAntigravity,
        QuotaWindow::Weekly,
        "Weekly",
        1_500,
        Some(1_796_083_200),
    );

    let wrapped = r#"{"response":{"buckets":[
        {"bucket_id":"gemini-7d","remaining_fraction":0.048171733,"reset_time":"2026-12-03T07:02:54Z"},
        {"bucket_id":"gemini-5h","remaining_fraction":0.0007671333,"reset_time":"2026-11-27T17:14:28Z"}
    ]}}"#;
    let observations = parse(SubscriptionRoute::GeminiAntigravity, wrapped);
    assert_eq!(observations.len(), 2);
    assert_observation(
        &observations[0],
        SubscriptionRoute::GeminiAntigravity,
        QuotaWindow::Session,
        "5h",
        9_992,
        Some(1_795_799_668),
    );
    assert_observation(
        &observations[1],
        SubscriptionRoute::GeminiAntigravity,
        QuotaWindow::Weekly,
        "Weekly",
        9_518,
        Some(1_796_281_374),
    );
}

#[test]
fn malformed_and_duplicate_key_payloads_fail_closed() {
    for (route, payload) in [
        (SubscriptionRoute::OpenAiCodex, "not json"),
        (SubscriptionRoute::OpenAiCodex, "[]"),
        (SubscriptionRoute::OpenAiCodex, "{}"),
        (
            SubscriptionRoute::OpenAiCodex,
            r#"{"rate_limit":{"primary_window":{"used_percent":5,"percent_left":50,"limit_window_seconds":18000}}}"#,
        ),
        (
            SubscriptionRoute::AnthropicClaudeCode,
            r#"{"five_hour":{"utilization":8,"percent":8}}"#,
        ),
        (
            SubscriptionRoute::AnthropicClaudeCode,
            r#"{"seven_day_opus":{"utilization":8}}"#,
        ),
        (
            SubscriptionRoute::AnthropicClaudeCode,
            r#"{"five_hour":{"utilization":8},"extra":1}"#,
        ),
        (
            SubscriptionRoute::GeminiAntigravity,
            r#"{"buckets":[{"modelId":"gemini-2.5-pro","remainingFraction":0.9}]}"#,
        ),
        (
            SubscriptionRoute::GeminiAntigravity,
            r#"{"groups":[],"buckets":[]}"#,
        ),
    ] {
        assert_eq!(
            error_label(route, payload),
            "quota_usage_malformed",
            "payload: {payload}"
        );
    }

    let duplicate = r#"{"rate_limit":{"primary_window":{"used_percent":5,"used_percent":6,"limit_window_seconds":18000}}}"#;
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, duplicate),
        "quota_usage_duplicate_key"
    );
    let duplicate_nested = r#"{"five_hour":{"utilization":8,"utilization":9}}"#;
    assert_eq!(
        error_label(SubscriptionRoute::AnthropicClaudeCode, duplicate_nested),
        "quota_usage_duplicate_key"
    );
}

#[test]
fn unknown_window_shapes_and_duplicate_windows_fail_closed() {
    let unknown_seconds =
        r#"{"rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":3600}}}"#;
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, unknown_seconds),
        "quota_usage_unknown_window"
    );
    let duplicate_window = r#"{"rate_limit":{
        "primary_window":{"used_percent":5,"limit_window_seconds":18000},
        "secondary_window":{"used_percent":6,"limit_window_seconds":18000}
    }}"#;
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, duplicate_window),
        "quota_usage_malformed"
    );
    let unknown_kind =
        r#"{"five_hour":{"utilization":8},"limits":[{"kind":"monthly","percent":1}]}"#;
    assert_eq!(
        error_label(SubscriptionRoute::AnthropicClaudeCode, unknown_kind),
        "quota_usage_unknown_window"
    );
    let unknown_bucket =
        r#"{"buckets":[{"bucketId":"gemini-image-5h","remaining":{"remainingFraction":0.1}}]}"#;
    assert_eq!(
        error_label(SubscriptionRoute::GeminiAntigravity, unknown_bucket),
        "quota_usage_unknown_window"
    );
    let duplicate_bucket = r#"{"buckets":[
        {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}},
        {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.2}}
    ]}"#;
    assert_eq!(
        error_label(SubscriptionRoute::GeminiAntigravity, duplicate_bucket),
        "quota_usage_malformed"
    );
}

#[test]
fn out_of_range_values_and_bad_resets_fail_closed() {
    let high =
        r#"{"rate_limit":{"primary_window":{"used_percent":101,"limit_window_seconds":18000}}}"#;
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, high),
        "quota_usage_value"
    );
    let negative =
        r#"{"rate_limit":{"primary_window":{"percent_left":-1,"limit_window_seconds":18000}}}"#;
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, negative),
        "quota_usage_value"
    );
    let fraction =
        r#"{"buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":1.5}}]}"#;
    assert_eq!(
        error_label(SubscriptionRoute::GeminiAntigravity, fraction),
        "quota_usage_value"
    );
    let bad_text = r#"{"rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":18000,"reset_at":"bald"}}}"#;
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, bad_text),
        "quota_usage_reset"
    );
    let zero = r#"{"rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":18000,"reset_at":0}}}"#;
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, zero),
        "quota_usage_reset"
    );
    let too_far = r#"{"rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":18000,"reset_at":4102444801}}}"#;
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, too_far),
        "quota_usage_reset"
    );
}

#[test]
fn oversized_payloads_and_over_bound_fields_fail_closed() {
    let payload = format!(
        "{}{}",
        " ".repeat(MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES),
        r#"{"rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":18000}}}"#
    );
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, &payload),
        "quota_usage_over_bound"
    );
    let long_plan = format!(
        r#"{{"plan_type":"{}","rate_limit":{{"primary_window":{{"used_percent":5,"limit_window_seconds":18000}}}}}}"#,
        "x".repeat(200)
    );
    assert_eq!(
        error_label(SubscriptionRoute::OpenAiCodex, &long_plan),
        "quota_usage_over_bound"
    );
    let too_many = r#"{"groups":[
        {"displayName":"A","buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}}]},
        {"displayName":"B","buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}}]},
        {"displayName":"C","buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}}]},
        {"displayName":"D","buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}}]},
        {"displayName":"E","buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}}]},
        {"displayName":"F","buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}}]},
        {"displayName":"G","buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}}]},
        {"displayName":"H","buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}}]},
        {"displayName":"I","buckets":[{"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}}]}
    ]}"#;
    assert_eq!(
        error_label(SubscriptionRoute::GeminiAntigravity, too_many),
        "quota_usage_over_bound"
    );

    // Two groups of five buckets stay under the per-group bound but exceed
    // the documented eight-bucket payload bound.
    let grouped_over_bound = r#"{"groups":[
        {"displayName":"A","buckets":[
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}},
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.2}},
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.3}},
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.4}},
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.5}}
        ]},
        {"displayName":"B","buckets":[
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.1}},
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.2}},
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.3}},
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.4}},
            {"bucketId":"gemini-5h","remaining":{"remainingFraction":0.5}}
        ]}
    ]}"#;
    assert_eq!(
        error_label(SubscriptionRoute::GeminiAntigravity, grouped_over_bound),
        "quota_usage_over_bound"
    );
}

#[test]
fn deeply_nested_payloads_fail_closed_without_duplicate_key_label() {
    let nested = format!("{}0{}", "[".repeat(40), "]".repeat(40));
    let payload = format!(r#"{{"rate_limit":{{"primary_window":{nested}}}}}"#);
    let label = error_label(SubscriptionRoute::OpenAiCodex, &payload);
    assert_eq!(label, "quota_usage_over_bound");
    assert_ne!(label, "quota_usage_duplicate_key");

    // Past the serde_json recursion limit the payload is malformed, never a
    // duplicate-key report.
    let too_deep = format!("{}0{}", "[".repeat(200), "]".repeat(200));
    let payload = format!(r#"{{"rate_limit":{{"primary_window":{too_deep}}}}}"#);
    let label = error_label(SubscriptionRoute::OpenAiCodex, &payload);
    assert_eq!(label, "quota_usage_malformed");
    assert_ne!(label, "quota_usage_duplicate_key");
}

#[test]
fn parser_error_labels_are_distinct() {
    let labels = [
        PlanQuotaUsageError::Malformed.label(),
        PlanQuotaUsageError::DuplicateKey.label(),
        PlanQuotaUsageError::OverBound.label(),
        PlanQuotaUsageError::UnknownWindow.label(),
        PlanQuotaUsageError::Value.label(),
        PlanQuotaUsageError::Reset.label(),
    ];
    let mut unique = labels.to_vec();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), labels.len());
}

struct ProbeClock(AtomicI64);

impl ProbeClock {
    fn new(now: i64) -> Self {
        Self(AtomicI64::new(now))
    }

    fn advance(&self, seconds: i64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

impl Clock for ProbeClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

fn subscription_rule(provider: &str, account_id: &str) -> LiveRouteRule {
    LiveRouteRule {
        key: LiveRouteKey::new(provider, account_id),
        mode: RouteBillingMode::Subscription,
    }
}

fn api_key_rule(provider: &str, account_id: &str) -> LiveRouteRule {
    let usd = |amount: f64| BillingAmount {
        currency: "USD".into(),
        amount,
    };
    LiveRouteRule {
        key: LiveRouteKey::new(provider, account_id),
        mode: RouteBillingMode::ApiKey {
            total: usd(5.0),
            per_run: usd(1.0),
        },
    }
}

fn openai_test_token() -> String {
    let payload = base64url_encode(
        br#"{"https://api.openai.com/auth":{"chatgpt_account_id":"acct-openai-1"}}"#,
    );
    format!(
        "{}.{}.c2ln",
        base64url_encode(br#"{"alg":"none"}"#),
        payload
    )
}

fn provider_token() -> String {
    format!("probe-access-{PROBE_CANARY}")
}

fn fixture_transport() -> FixtureHttpTransport {
    FixtureHttpTransport::new(2_000)
}

fn valid_payload(route: SubscriptionRoute) -> String {
    match route {
        SubscriptionRoute::OpenAiCodex => format!(
            r#"{{"rate_limit":{{"limit_reached":false,"primary_window":{{"used_percent":45,"limit_window_seconds":18000,"reset_at":{}}},"secondary_window":{{"used_percent":20,"limit_window_seconds":604800,"reset_at":{}}}}}}}"#,
            PROBE_NOW + 7_200,
            PROBE_NOW + 604_800
        ),
        SubscriptionRoute::AnthropicClaudeCode => format!(
            r#"{{"five_hour":{{"utilization":78.0,"resets_at":{}}},"seven_day":{{"utilization":13.0,"resets_at":{}}}}}"#,
            PROBE_NOW + 3_600,
            PROBE_NOW + 604_800
        ),
        SubscriptionRoute::GeminiAntigravity => format!(
            r#"{{"groups":[{{"displayName":"Gemini","buckets":[{{"bucketId":"gemini-5h","remaining":{{"remainingFraction":0.5,"resetTime":{}}}}},{{"bucketId":"gemini-weekly","remainingFraction":0.25,"resetTime":{}}}]}}]}}"#,
            PROBE_NOW + 3_600,
            PROBE_NOW + 604_800
        ),
    }
}

struct RefusingTransport;

impl Transport for RefusingTransport {
    fn send(
        &self,
        _request: &impkeeper_providers::transport::HttpRequest,
    ) -> Result<impkeeper_providers::transport::HttpResponse, TransportError> {
        Err(TransportError::Io("refused".into()))
    }
}

#[test]
fn plan_quota_usage_request_builds_recorded_shapes_and_refuses_bad_inputs() {
    let token = openai_test_token();
    let bearer = format!("Bearer {token}");
    let openai = plan_quota_usage_request(
        SubscriptionRoute::OpenAiCodex,
        "https://chatgpt.com",
        &token,
        None,
    )
    .expect("openai request");
    assert_eq!(openai.method, "GET");
    assert_eq!(openai.scheme, "https");
    assert_eq!(openai.host, "chatgpt.com");
    assert_eq!(openai.port, 443);
    assert_eq!(openai.path, "/backend-api/wham/usage");
    assert!(openai.body.is_empty());
    assert_eq!(openai.header_value("authorization"), Some(bearer.as_str()));
    assert_eq!(
        openai.header_value("chatgpt-account-id"),
        Some("acct-openai-1")
    );
    assert_eq!(openai.header_value("accept"), Some("application/json"));
    assert_eq!(
        openai.max_response_bytes,
        MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES
    );

    let anthropic = plan_quota_usage_request(
        SubscriptionRoute::AnthropicClaudeCode,
        "https://api.anthropic.com",
        &provider_token(),
        None,
    )
    .expect("anthropic request");
    assert_eq!(anthropic.method, "GET");
    assert_eq!(anthropic.path, "/api/oauth/usage");
    assert!(anthropic.body.is_empty());
    assert_eq!(
        anthropic.header_value("authorization"),
        Some(format!("Bearer {}", provider_token()).as_str())
    );
    assert_eq!(
        anthropic.header_value("anthropic-beta"),
        Some(ANTHROPIC_USAGE_BETA)
    );
    assert_eq!(
        anthropic.header_value("anthropic-version"),
        Some(ANTHROPIC_VERSION)
    );
    assert_eq!(
        anthropic.header_value("user-agent"),
        Some(CLAUDE_CODE_USER_AGENT)
    );

    let gemini = plan_quota_usage_request(
        SubscriptionRoute::GeminiAntigravity,
        "https://cloudcode-pa.googleapis.com",
        &provider_token(),
        Some("proj-123"),
    )
    .expect("gemini request");
    assert_eq!(gemini.method, "POST");
    assert_eq!(gemini.path, "/v1internal:retrieveUserQuotaSummary");
    assert_eq!(
        gemini.header_value("user-agent"),
        Some("antigravity/cli/1.5.18")
    );
    assert_eq!(
        gemini.header_value("content-type"),
        Some("application/json")
    );
    let body: serde_json::Value = serde_json::from_slice(&gemini.body).expect("json body");
    assert_eq!(body, serde_json::json!({ "project": "proj-123" }));
    assert!(gemini.body.len() <= MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES);

    // A loopback fixture base keeps the recorded path suffix.
    let loopback = plan_quota_usage_request(
        SubscriptionRoute::OpenAiCodex,
        "http://127.0.0.1:9999/",
        &token,
        None,
    )
    .expect("loopback request");
    assert_eq!(loopback.scheme, "http");
    assert_eq!(loopback.port, 9999);
    assert_eq!(loopback.path, "/backend-api/wham/usage");

    assert_eq!(
        plan_quota_usage_request(
            SubscriptionRoute::OpenAiCodex,
            "https://chatgpt.com",
            "",
            None
        ),
        Err(SubscriptionError::TokenInvalid)
    );
    assert_eq!(
        plan_quota_usage_request(
            SubscriptionRoute::OpenAiCodex,
            "https://chatgpt.com",
            "bad\r\ntoken",
            None
        ),
        Err(SubscriptionError::TokenInvalid)
    );
    assert_eq!(
        plan_quota_usage_request(
            SubscriptionRoute::AnthropicClaudeCode,
            "not-a-url",
            &provider_token(),
            None
        ),
        Err(SubscriptionError::RouteUnavailable)
    );
    assert_eq!(
        plan_quota_usage_request(
            SubscriptionRoute::GeminiAntigravity,
            "https://cloudcode-pa.googleapis.com",
            &provider_token(),
            None
        ),
        Err(SubscriptionError::ProjectUnavailable)
    );
    assert_eq!(
        plan_quota_usage_request(
            SubscriptionRoute::GeminiAntigravity,
            "https://cloudcode-pa.googleapis.com",
            &provider_token(),
            Some("bad project")
        ),
        Err(SubscriptionError::ProjectUnavailable)
    );
}

#[test]
fn plan_quota_probe_requests_hit_loopback_once_per_route_and_classify_reported() {
    for (provider, account_id, route) in [
        ("openai", "acct-openai-1", SubscriptionRoute::OpenAiCodex),
        (
            "anthropic",
            "acct-anthropic-1",
            SubscriptionRoute::AnthropicClaudeCode,
        ),
        (
            "gemini",
            "acct-gemini-1",
            SubscriptionRoute::GeminiAntigravity,
        ),
    ] {
        let server = FixtureServer::start(vec![FixtureResponse {
            status: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: valid_payload(route).into_bytes(),
            delay_ms: 0,
            chunks: Vec::new(),
        }]);
        let policy = PlanQuotaProbePolicy::from_values(
            true,
            true,
            vec![subscription_rule(provider, account_id)],
        );
        let mut ledger = PlanQuotaProbeLedger::new();
        let clock = ProbeClock::new(PROBE_NOW);
        let token = match route {
            SubscriptionRoute::OpenAiCodex => openai_test_token(),
            _ => provider_token(),
        };
        let invocation = PlanQuotaProbeInvocation {
            route: LiveRouteKey::new(provider, account_id),
            base_url: &server.base_url(),
            access_token: &token,
            cloudcode_project: (route == SubscriptionRoute::GeminiAntigravity)
                .then_some("proj-123"),
        };
        let reading = probe_plan_quota_usage(
            &policy,
            &mut ledger,
            &invocation,
            &fixture_transport(),
            &clock,
        )
        .expect("authorized probe");
        let PlanQuotaReading::Reported {
            route: reading_route,
            recorded_at,
            observations,
        } = &reading
        else {
            panic!("expected reported, got {reading:?}");
        };
        assert_eq!(*reading_route, route);
        assert_eq!(*recorded_at, PROBE_NOW);
        assert_eq!(reading.label(), "reported");
        assert_eq!(observations.len(), 2);
        assert_eq!(observations[0].window_label, "5h");
        assert_eq!(observations[1].window_label, "Weekly");
        assert_eq!(ledger.last_probe_at(&invocation.route), Some(PROBE_NOW));

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        match route {
            SubscriptionRoute::OpenAiCodex => {
                assert_eq!(request.method, "GET");
                assert_eq!(request.path, "/backend-api/wham/usage");
                assert_eq!(
                    request.header("authorization"),
                    Some(format!("Bearer {token}").as_str())
                );
                assert_eq!(request.header("chatgpt-account-id"), Some("acct-openai-1"));
                assert!(request.body.is_empty());
            }
            SubscriptionRoute::AnthropicClaudeCode => {
                assert_eq!(request.method, "GET");
                assert_eq!(request.path, "/api/oauth/usage");
                assert_eq!(
                    request.header("authorization"),
                    Some(format!("Bearer {token}").as_str())
                );
                assert_eq!(request.header("anthropic-beta"), Some(ANTHROPIC_USAGE_BETA));
                assert_eq!(request.header("anthropic-version"), Some(ANTHROPIC_VERSION));
                assert_eq!(request.header("user-agent"), Some(CLAUDE_CODE_USER_AGENT));
                assert!(request.body.is_empty());
            }
            SubscriptionRoute::GeminiAntigravity => {
                assert_eq!(request.method, "POST");
                assert_eq!(request.path, "/v1internal:retrieveUserQuotaSummary");
                assert_eq!(
                    request.header("authorization"),
                    Some(format!("Bearer {token}").as_str())
                );
                assert_eq!(
                    request.body_json(),
                    Some(serde_json::json!({ "project": "proj-123" }))
                );
            }
        }
        assert!(!request.path.starts_with("https://"));
        if route != SubscriptionRoute::OpenAiCodex {
            assert!(
                request
                    .header("authorization")
                    .is_some_and(|value| value.contains(PROBE_CANARY)),
                "the canary must be present in the loopback request header"
            );
        }
        assert!(!reading.label().contains(PROBE_CANARY));
        assert!(
            !format!("{reading:?}").contains(PROBE_CANARY),
            "the access token canary must never appear in a reading"
        );
    }
}

#[test]
fn plan_quota_probe_denies_without_opt_in_or_route_rule_and_makes_no_call() {
    let server = FixtureServer::start(vec![FixtureResponse::json(
        200,
        &serde_json::json!({"five_hour":{"utilization":10.0}}),
    )]);
    let token = provider_token();
    let clock = ProbeClock::new(PROBE_NOW);
    let invocation = PlanQuotaProbeInvocation {
        route: LiveRouteKey::new("anthropic", "acct-1"),
        base_url: &server.base_url(),
        access_token: &token,
        cloudcode_project: None,
    };
    let cases = [
        (
            PlanQuotaProbePolicy::deny_all(),
            "quota_probe_opt_in_required",
        ),
        (
            PlanQuotaProbePolicy::from_values(
                true,
                false,
                vec![subscription_rule("anthropic", "acct-1")],
            ),
            "quota_probe_opt_in_required",
        ),
        (
            PlanQuotaProbePolicy::from_values(
                false,
                true,
                vec![subscription_rule("anthropic", "acct-1")],
            ),
            "live_not_allowed",
        ),
        (
            PlanQuotaProbePolicy::from_values(true, true, vec![]),
            "live_route_missing",
        ),
        (
            PlanQuotaProbePolicy::from_values(
                true,
                true,
                vec![subscription_rule("anthropic", "other-acct")],
            ),
            "live_route_missing",
        ),
        (
            PlanQuotaProbePolicy::from_values(
                true,
                true,
                vec![subscription_rule("anthropic", "bad account")],
            ),
            "live_route_invalid",
        ),
    ];
    for (policy, expected) in cases {
        let mut ledger = PlanQuotaProbeLedger::new();
        let denied = probe_plan_quota_usage(
            &policy,
            &mut ledger,
            &invocation,
            &fixture_transport(),
            &clock,
        )
        .expect_err("probe denied");
        assert_eq!(denied.label(), expected);
        assert_eq!(server.request_count(), 0);
        assert_eq!(ledger.last_probe_at(&invocation.route), None);
    }

    // The same fixture route is authorized and makes exactly one call once the
    // opt-in and a valid subscription rule are present.
    let policy = PlanQuotaProbePolicy::from_values(
        true,
        true,
        vec![subscription_rule("anthropic", "acct-1")],
    );
    let mut ledger = PlanQuotaProbeLedger::new();
    let reading = probe_plan_quota_usage(
        &policy,
        &mut ledger,
        &invocation,
        &fixture_transport(),
        &clock,
    )
    .expect("authorized probe");
    assert_eq!(reading.label(), "reported");
    assert_eq!(server.request_count(), 1);
}

#[test]
fn plan_quota_probe_refuses_second_call_inside_interval_and_allows_after_it() {
    let server = FixtureServer::start(vec![
        FixtureResponse::json(200, &serde_json::json!({"five_hour":{"utilization":10.0}})),
        FixtureResponse::json(200, &serde_json::json!({"five_hour":{"utilization":20.0}})),
    ]);
    let policy = PlanQuotaProbePolicy::from_values(
        true,
        true,
        vec![subscription_rule("anthropic", "acct-1")],
    );
    let mut ledger = PlanQuotaProbeLedger::new();
    let clock = ProbeClock::new(PROBE_NOW);
    let token = provider_token();
    let invocation = PlanQuotaProbeInvocation {
        route: LiveRouteKey::new("anthropic", "acct-1"),
        base_url: &server.base_url(),
        access_token: &token,
        cloudcode_project: None,
    };
    let first = probe_plan_quota_usage(
        &policy,
        &mut ledger,
        &invocation,
        &fixture_transport(),
        &clock,
    )
    .expect("first probe");
    assert_eq!(first.label(), "reported");
    assert_eq!(server.request_count(), 1);
    assert_eq!(ledger.last_probe_at(&invocation.route), Some(PROBE_NOW));

    let refused = probe_plan_quota_usage(
        &policy,
        &mut ledger,
        &invocation,
        &fixture_transport(),
        &clock,
    )
    .expect_err("second probe inside the interval");
    assert_eq!(refused.label(), "quota_probe_interval");
    assert_eq!(server.request_count(), 1);

    clock.advance(MIN_PLAN_QUOTA_PROBE_INTERVAL_SECONDS - 1);
    let refused = probe_plan_quota_usage(
        &policy,
        &mut ledger,
        &invocation,
        &fixture_transport(),
        &clock,
    )
    .expect_err("still inside the interval");
    assert_eq!(refused.label(), "quota_probe_interval");
    assert_eq!(server.request_count(), 1);

    clock.advance(1);
    let second = probe_plan_quota_usage(
        &policy,
        &mut ledger,
        &invocation,
        &fixture_transport(),
        &clock,
    )
    .expect("probe after the interval");
    assert_eq!(second.label(), "reported");
    assert_eq!(server.request_count(), 2);
    assert_eq!(
        ledger.last_probe_at(&invocation.route),
        Some(PROBE_NOW + MIN_PLAN_QUOTA_PROBE_INTERVAL_SECONDS)
    );
}

#[test]
fn plan_quota_probe_classifies_unsupported_unknown_and_stale_without_zero() {
    let clock = ProbeClock::new(PROBE_NOW);
    let token = provider_token();

    // Unsupported: a provider without a subscription usage endpoint, even with
    // the default policy, makes no request.
    let server = FixtureServer::start(vec![FixtureResponse::json(
        200,
        &serde_json::json!({"five_hour":{"utilization":10.0}}),
    )]);
    let mut ledger = PlanQuotaProbeLedger::new();
    let local = PlanQuotaProbeInvocation {
        route: LiveRouteKey::new("local", "acct-1"),
        base_url: &server.base_url(),
        access_token: &token,
        cloudcode_project: None,
    };
    let unsupported = probe_plan_quota_usage(
        &PlanQuotaProbePolicy::deny_all(),
        &mut ledger,
        &local,
        &fixture_transport(),
        &clock,
    )
    .expect("unsupported classification");
    assert_eq!(unsupported.label(), "unsupported");
    assert!(matches!(
        unsupported,
        PlanQuotaReading::Unsupported { ref provider, recorded_at }
            if provider == "local" && recorded_at == PROBE_NOW
    ));
    assert_eq!(server.request_count(), 0);

    // Unsupported: an API-key route rule has no plan-quota usage endpoint.
    let api_key_policy =
        PlanQuotaProbePolicy::from_values(true, true, vec![api_key_rule("anthropic", "acct-1")]);
    let api_key_invocation = PlanQuotaProbeInvocation {
        route: LiveRouteKey::new("anthropic", "acct-1"),
        base_url: &server.base_url(),
        access_token: &token,
        cloudcode_project: None,
    };
    let unsupported = probe_plan_quota_usage(
        &api_key_policy,
        &mut ledger,
        &api_key_invocation,
        &fixture_transport(),
        &clock,
    )
    .expect("api-key route unsupported");
    assert_eq!(unsupported.label(), "unsupported");
    assert_eq!(server.request_count(), 0);

    // Unknown: malformed, non-2xx and empty payloads classify unknown with a
    // fixed label and no observations.
    let responses = vec![
        (
            FixtureResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: b"not-json".to_vec(),
                delay_ms: 0,
                chunks: Vec::new(),
            },
            PlanQuotaUsageError::Malformed.label(),
        ),
        (
            FixtureResponse::json(500, &serde_json::json!({"error":"fixture"})),
            PROBE_HTTP_STATUS_FAILURE_LABEL,
        ),
        (
            FixtureResponse::json(
                200,
                &serde_json::json!({
                    "limits": vec![serde_json::json!({"kind":"seven_day","percent":1.0}); 9]
                }),
            ),
            PlanQuotaUsageError::OverBound.label(),
        ),
        (
            FixtureResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: Vec::new(),
                delay_ms: 0,
                chunks: Vec::new(),
            },
            PlanQuotaUsageError::Malformed.label(),
        ),
    ];
    for (index, (response, expected_label)) in responses.into_iter().enumerate() {
        let server = FixtureServer::start(vec![response]);
        let account = format!("acct-{index}");
        let policy = PlanQuotaProbePolicy::from_values(
            true,
            true,
            vec![subscription_rule("anthropic", &account)],
        );
        let invocation = PlanQuotaProbeInvocation {
            route: LiveRouteKey::new("anthropic", &account),
            base_url: &server.base_url(),
            access_token: &token,
            cloudcode_project: None,
        };
        let mut ledger = PlanQuotaProbeLedger::new();
        let reading = probe_plan_quota_usage(
            &policy,
            &mut ledger,
            &invocation,
            &fixture_transport(),
            &clock,
        )
        .expect("unknown classification");
        assert_eq!(reading.label(), "unknown");
        let PlanQuotaReading::Unknown {
            recorded_at,
            failure_label,
            ..
        } = reading
        else {
            panic!("expected unknown");
        };
        assert_eq!(recorded_at, PROBE_NOW);
        assert_eq!(failure_label, expected_label);
        assert!(!failure_label.contains(PROBE_CANARY));
        assert_eq!(server.request_count(), 1);
        assert_eq!(ledger.last_probe_at(&invocation.route), Some(PROBE_NOW));
    }

    // Unknown on a transport failure; the probe time is still recorded.
    let policy = PlanQuotaProbePolicy::from_values(
        true,
        true,
        vec![subscription_rule("anthropic", "acct-transport")],
    );
    let invocation = PlanQuotaProbeInvocation {
        route: LiveRouteKey::new("anthropic", "acct-transport"),
        base_url: "http://127.0.0.1:9",
        access_token: &token,
        cloudcode_project: None,
    };
    let mut ledger = PlanQuotaProbeLedger::new();
    let reading = probe_plan_quota_usage(
        &policy,
        &mut ledger,
        &invocation,
        &RefusingTransport,
        &clock,
    )
    .expect("transport failure classification");
    assert_eq!(reading.label(), "unknown");
    assert!(matches!(
        reading,
        PlanQuotaReading::Unknown { failure_label, .. }
            if failure_label == PROBE_TRANSPORT_FAILURE_LABEL
    ));
    assert_eq!(ledger.last_probe_at(&invocation.route), Some(PROBE_NOW));

    // Stale: a valid payload whose provider reset already passed is stale and
    // never reported; the observations keep the provider reset, not zero.
    let past_payload = format!(
        r#"{{"five_hour":{{"utilization":12.0,"resets_at":{}}},"seven_day":{{"utilization":34.0,"resets_at":{}}}}}"#,
        PROBE_NOW - 1,
        PROBE_NOW + 3_600
    );
    let server = FixtureServer::start(vec![FixtureResponse {
        status: 200,
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: past_payload.into_bytes(),
        delay_ms: 0,
        chunks: Vec::new(),
    }]);
    let policy = PlanQuotaProbePolicy::from_values(
        true,
        true,
        vec![subscription_rule("anthropic", "acct-stale")],
    );
    let invocation = PlanQuotaProbeInvocation {
        route: LiveRouteKey::new("anthropic", "acct-stale"),
        base_url: &server.base_url(),
        access_token: &token,
        cloudcode_project: None,
    };
    let mut ledger = PlanQuotaProbeLedger::new();
    let reading = probe_plan_quota_usage(
        &policy,
        &mut ledger,
        &invocation,
        &fixture_transport(),
        &clock,
    )
    .expect("stale classification");
    assert_eq!(reading.label(), "stale");
    match reading {
        PlanQuotaReading::Stale {
            route,
            observations,
            ..
        } => {
            assert_eq!(route, SubscriptionRoute::AnthropicClaudeCode);
            assert_eq!(observations.len(), 2);
            assert_eq!(observations[0].reset_at, Some(PROBE_NOW - 1));
            assert_eq!(observations[0].used_value, 1_200);
        }
        other => panic!("expected stale, got {other:?}"),
    }
    assert_eq!(server.request_count(), 1);
}
