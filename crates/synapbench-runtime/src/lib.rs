//! Bounded, read-only report runs over WP03 normalized provider events.
//! No transport, filesystem path selection or credential access is granted here.

use serde::{Deserialize, Serialize};
use serde_json::json;
use synapbench_providers::contract::{
    ErrorKind, Message, NormalizedEvent, ProviderRequest, Role, ToolSpec,
};
use synapbench_security::policy::{Decision, PolicyEngine, PolicyRequest, Profile, RiskTier};

const TOOL: &str = "read_test_report";
pub const MAX_REPORT_BYTES: usize = 4096;
const MAX_EVENTS_PER_TURN: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    ToolDenied,
    ReportUnavailable,
    InvalidStream,
    MissingEvidence,
    CitationMismatch,
    Cancelled,
    Waiting,
    ProviderFailed,
}

#[derive(Debug, Serialize)]
pub struct RunResult {
    pub outcome: Outcome,
    pub answer: Option<String>,
    pub events: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_error: Option<ErrorKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_at: Option<i64>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Citation {
    test: String,
    file: String,
    line: u32,
}

impl Citation {
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_REPORT_BYTES {
            return None;
        }
        let citation: Self = serde_json::from_slice(bytes).ok()?;
        let file_ok = citation.file.len() <= 160
            && citation.file.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            });
        let test_ok = !citation.test.is_empty()
            && citation.test.len() <= 160
            && citation
                .test
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_:".contains(&b));
        (file_ok && test_ok && citation.line > 0).then_some(citation)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    project: String,
}

#[derive(Debug)]
enum Turn {
    Tool(TargetProject),
    Text(String),
}

#[derive(Debug)]
struct TargetProject(String);

#[derive(Debug)]
enum Failure {
    Runtime(Outcome),
    Provider {
        kind: ErrorKind,
        retry_after_s: Option<u64>,
        reset_at: Option<i64>,
    },
}

impl From<Outcome> for Failure {
    fn from(outcome: Outcome) -> Self {
        Self::Runtime(outcome)
    }
}

fn receive(
    stream: impl IntoIterator<Item = NormalizedEvent>,
    cancelled: &impl Fn() -> bool,
) -> Result<Turn, Failure> {
    let mut text = String::new();
    let mut tool = None;
    let mut terminal = None;
    for (index, event) in stream.into_iter().enumerate() {
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        if index >= MAX_EVENTS_PER_TURN || terminal.is_some() {
            return Err(Outcome::InvalidStream.into());
        }
        match event {
            NormalizedEvent::TextDelta { text: part } => {
                if part.len() > MAX_REPORT_BYTES - text.len() {
                    return Err(Outcome::InvalidStream.into());
                }
                text.push_str(&part);
            }
            NormalizedEvent::ToolCall {
                id,
                name,
                arguments_json,
            } => {
                if id.is_empty() || id.len() > 128 || tool.is_some() || name != TOOL {
                    return Err(Outcome::InvalidStream.into());
                }
                let Target { project } =
                    serde_json::from_value(arguments_json).map_err(|_| Outcome::InvalidStream)?;
                if project.is_empty()
                    || project.len() > 128
                    || !project
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                {
                    return Err(Outcome::InvalidStream.into());
                }
                tool = Some(TargetProject(project));
            }
            NormalizedEvent::Done { stop_reason, .. } => terminal = Some(Ok(stop_reason)),
            NormalizedEvent::Error {
                kind,
                retry_after_s,
                reset_at,
                ..
            } => {
                terminal = Some(Err(Failure::Provider {
                    kind,
                    retry_after_s,
                    reset_at,
                }));
            }
            NormalizedEvent::ReasoningDelta { .. } | NormalizedEvent::Usage { .. } => {}
        }
    }
    if cancelled() {
        return Err(Outcome::Cancelled.into());
    }
    let reason = terminal.ok_or(Outcome::InvalidStream)??;
    match (reason.as_str(), tool, text.is_empty()) {
        ("tool_use", Some(target), true) => Ok(Turn::Tool(target)),
        ("stop", None, false) => Ok(Turn::Text(text)),
        _ => Err(Outcome::InvalidStream.into()),
    }
}

/// The trusted caller owns the route and binds `read_report` to an exact report
/// before calling. The model never supplies a path or arguments to that reader.
/// Cancellation is cooperative; this function cannot preempt a blocked adapter.
pub fn run_report<I: IntoIterator<Item = NormalizedEvent>>(
    mut request: ProviderRequest,
    policy: &PolicyEngine,
    mut provider: impl FnMut(&ProviderRequest) -> I,
    read_report: impl FnOnce() -> Option<Vec<u8>>,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    let mut events = Vec::new();
    let work = (|| {
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        request.tools = vec![ToolSpec {
            name: TOOL.into(),
            description: "Read the bound test report for the current project.".into(),
            schema: json!({
                "type": "object", "properties": {"project": {"type": "string"}},
                "required": ["project"], "additionalProperties": false
            }),
        }];
        request
            .validate_bounds()
            .map_err(|_| Outcome::InvalidStream)?;
        events.push("provider_started");
        let Turn::Tool(TargetProject(target_project)) = receive(provider(&request), &cancelled)?
        else {
            return Err(Outcome::MissingEvidence.into());
        };
        let decision = policy.evaluate(&PolicyRequest {
            profile: Profile::Observer,
            risk: RiskTier::R0Observe,
            operation: TOOL.into(),
            caller_project: request.project_id.clone(),
            target_project,
            isolation_required: false, // Only the trusted, bound fixture reader is available.
            isolation_satisfied: false,
            budget_exhausted: false,
            untrusted_context: None,
        });
        if !matches!(decision, Decision::Allow { .. }) {
            return Err(Outcome::ToolDenied.into());
        }
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        let bytes = read_report().ok_or(Outcome::ReportUnavailable)?;
        let report = Citation::parse(&bytes).ok_or(Outcome::ReportUnavailable)?;
        events.push("report_read");
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        request.tools.clear();
        request.messages.push(Message {
            role: Role::Tool,
            content: serde_json::to_string(&report).map_err(|_| Outcome::ReportUnavailable)?,
        });
        events.push("provider_started");
        let Turn::Text(text) = receive(provider(&request), &cancelled)? else {
            return Err(Outcome::InvalidStream.into());
        };
        if Citation::parse(text.as_bytes()).as_ref() != Some(&report) {
            return Err(Outcome::CitationMismatch.into());
        }
        Ok(format!(
            "`{}` failed at `{}:{}`.",
            report.test, report.file, report.line
        ))
    })();
    let (outcome, answer, provider_error, terminal) = match work {
        Ok(answer) => (Outcome::Completed, Some(answer), None, "completed"),
        Err(Failure::Runtime(outcome)) => {
            let terminal = match outcome {
                Outcome::ToolDenied => "tool_denied",
                Outcome::Cancelled => "cancelled",
                _ => "failed",
            };
            (outcome, None, None, terminal)
        }
        Err(Failure::Provider {
            kind,
            retry_after_s,
            reset_at,
        }) => {
            let (outcome, terminal) = match kind {
                ErrorKind::RateLimited
                | ErrorKind::QuotaExhausted
                | ErrorKind::AuthExpired
                | ErrorKind::AuthRevoked => (Outcome::Waiting, "waiting"),
                ErrorKind::Cancelled => (Outcome::Cancelled, "cancelled"),
                _ => (Outcome::ProviderFailed, "failed"),
            };
            (
                outcome,
                None,
                Some((kind, retry_after_s, reset_at)),
                terminal,
            )
        }
    };
    events.push(terminal);
    let (provider_error, retry_after_s, reset_at) = provider_error
        .map_or((None, None, None), |(kind, retry, reset)| {
            (Some(kind), retry, reset)
        });
    RunResult {
        outcome,
        answer,
        events,
        provider_error,
        retry_after_s,
        reset_at,
    }
}
