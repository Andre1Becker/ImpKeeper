use synapbench_core::quota::{QuotaLabel, QuotaWindow};
use synapbench_providers::quota_usage::{
    MAX_PLAN_QUOTA_USAGE_PAYLOAD_BYTES, PlanQuotaUsageError, PlanQuotaUsageObservation,
    parse_subscription_quota_usage,
};
use synapbench_providers::subscription::SubscriptionRoute;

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
