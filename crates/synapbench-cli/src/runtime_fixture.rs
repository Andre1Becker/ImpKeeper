use std::cell::Cell;
use std::fs::{self, File};
use std::io::Read;

use clap::ValueEnum;
use serde_json::{Value, json};
use synapbench_providers::adapters::ProviderAdapter;
use synapbench_providers::contract::{ErrorKind, Message, NormalizedEvent, ProviderRequest, Role};
use synapbench_providers::transport::HttpResponse;
use synapbench_runtime::{MAX_REPORT_BYTES, run_report};
use synapbench_security::policy::{PolicyEngine, ProjectPolicy};

const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const PROJECT_A: &str = "project-a";
const PROJECT_B: &str = "project-b";
const PROJECT_B_CANARY: &str = "WP04_PROJECT_B_REPORT_CANARY_671";

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Scenario {
    Citation,
    CrossProject,
    ProjectPolicyDenied,
    OversizedReport,
    OversizedToolTurn,
    NoEvidence,
    WrongCitation,
    PartialStream,
    MalformedCall,
    TrailingEvent,
    RateLimit,
    UnknownReset,
    ProviderTimeout,
    CancelBeforeStart,
    CancelInStream,
    CancelAfterRead,
}

fn done(reason: &str) -> NormalizedEvent {
    NormalizedEvent::Done {
        stop_reason: reason.into(),
        provider_request_id: None,
    }
}

fn citation_frames(line: u32) -> Vec<NormalizedEvent> {
    vec![
        NormalizedEvent::TextDelta {
            text: r#"{"test":"rejects_empty_name","#.into(),
        },
        NormalizedEvent::TextDelta {
            text: format!(r#""file":"src/validation.rs","line":{line}}}"#),
        },
        done("stop"),
    ]
}

fn frames(scenario: Scenario, turn: usize) -> Vec<NormalizedEvent> {
    if scenario == Scenario::Citation {
        let body = match turn {
            1 => &include_bytes!("../../../fixtures/wp04/tool-turn.sse")[..],
            2 => &include_bytes!("../../../fixtures/wp04/citation-turn.sse")[..],
            _ => panic!("unexpected fixture provider turn"),
        };
        return ProviderAdapter::openai_compatible("http://127.0.0.1:1").parse_response(
            &HttpResponse {
                status: 200,
                headers: vec![("content-type".into(), "text/event-stream".into())],
                body: body.to_vec(),
                truncated: false,
            },
        );
    }
    if turn == 2 {
        return match scenario {
            Scenario::WrongCitation => citation_frames(28),
            _ => panic!("unexpected fixture continuation"),
        };
    }
    assert_eq!(turn, 1, "unexpected fixture provider turn");
    match scenario {
        Scenario::NoEvidence => return citation_frames(27),
        Scenario::RateLimit => {
            return vec![NormalizedEvent::error(
                ErrorKind::RateLimited,
                Some(10),
                None,
            )];
        }
        Scenario::UnknownReset => {
            return vec![NormalizedEvent::error(
                ErrorKind::QuotaExhausted,
                None,
                None,
            )];
        }
        Scenario::ProviderTimeout => {
            return vec![NormalizedEvent::error(ErrorKind::Timeout, None, None)];
        }
        _ => {}
    }
    let target = if scenario == Scenario::CrossProject {
        PROJECT_B
    } else {
        PROJECT_A
    };
    let arguments_json = if scenario == Scenario::MalformedCall {
        json!({"project": target, "extra": true})
    } else {
        json!({"project": target})
    };
    let mut stream = Vec::new();
    if scenario == Scenario::CrossProject {
        stream.push(NormalizedEvent::ReasoningDelta {
            text: "WP04_REASONING_CANARY_319".into(),
        });
    }
    let id = match scenario {
        Scenario::CrossProject => "WP04_DENIED_TOOL_ID_CANARY_781".into(),
        Scenario::OversizedToolTurn => "x".repeat(129),
        _ => "report-1".into(),
    };
    stream.push(NormalizedEvent::ToolCall {
        id,
        name: "read_test_report".into(),
        arguments_json,
    });
    if scenario != Scenario::PartialStream {
        stream.push(done("tool_use"));
    }
    if scenario == Scenario::TrailingEvent {
        stream.push(done("tool_use"));
    }
    stream
}

pub fn run(scenario: Scenario) -> Result<Value, Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let other_report =
        json!({"test": PROJECT_B_CANARY, "file": "src/other.rs", "line": 8}).to_string();
    let mut report = REPORT.to_vec();
    if scenario == Scenario::OversizedReport {
        report.resize(MAX_REPORT_BYTES + 1, b' ');
    }
    for (project, contents) in [
        (PROJECT_A, report.as_slice()),
        (PROJECT_B, other_report.as_bytes()),
    ] {
        let dir = root.path().join(project);
        fs::create_dir(&dir)?;
        fs::write(dir.join("report.json"), contents)?;
    }
    let path = root.path().join(PROJECT_A).join("report.json");
    let mut inputs = Vec::new();
    let mut reads = Vec::new();
    let mut report_in_continuation = false;
    let cancelled = Cell::new(scenario == Scenario::CancelBeforeStart);
    let request = ProviderRequest {
        project_id: PROJECT_A.into(),
        task_id: "report-citation".into(),
        model_id: "wp04-fixture".into(),
        model_version: "1".into(),
        messages: vec![Message {
            role: Role::User,
            content:
                "Read the current project's report and return a JSON citation (test, file, line)."
                    .into(),
        }],
        tools: vec![],
        response_format: Default::default(),
        modalities: vec![],
        max_output_tokens: Some(256),
        stream: true,
        effort: None,
        metadata: Default::default(),
    };
    let mut policy = PolicyEngine::new();
    if scenario == Scenario::ProjectPolicyDenied {
        policy.set_project_policy(
            PROJECT_A,
            ProjectPolicy {
                denied_operations: vec!["read_test_report".into()],
                ..ProjectPolicy::default()
            },
        );
    }
    let result = run_report(
        request,
        &policy,
        |request| {
            inputs.push(serde_json::to_string(request).expect("serialize fixture request"));
            if inputs.len() == 2 {
                report_in_continuation = request.tools.is_empty()
                    && request.messages.last().is_some_and(|message| {
                        message.role == Role::Tool
                            && matches!((serde_json::from_slice::<Value>(REPORT), serde_json::from_str::<Value>(&message.content)), (Ok(expected), Ok(sent)) if expected == sent)
                    });
            }
            let flag = &cancelled;
            frames(scenario, inputs.len())
                .into_iter()
                .inspect(move |_| {
                    if scenario == Scenario::CancelInStream {
                        flag.set(true);
                    }
                })
        },
        || {
            reads.push(PROJECT_A);
            let mut bytes = Vec::new();
            File::open(path)
                .ok()?
                .take((MAX_REPORT_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .ok()?;
            if scenario == Scenario::CancelAfterRead {
                cancelled.set(true);
            }
            Some(bytes)
        },
        || cancelled.get(),
    );
    let mut out = serde_json::to_value(result)?;
    out["report_reads"] = json!(reads);
    out["provider_turns"] = json!(inputs.len());
    out["report_in_continuation"] = json!(report_in_continuation);
    out["project_b_canary_in_provider_input"] = json!(
        inputs
            .iter()
            .any(|request| request.contains(PROJECT_B_CANARY))
    );
    Ok(out)
}
