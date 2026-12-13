//! Claude Code as a worker: `claude -p` reading and writing stream-json (FEAT-002 design,
//! "Workers"; observed in `docs/research/turn-events-claude-code.md`).
//!
//! A batch is one user message on the worker's input. The worker answers with one event per
//! line; the turn ends with one `result`. A turn completed only when that `result` says
//! `subtype: success`, `is_error: false` and `terminal_reason: completed`, each exactly so.
//! The `result` names its turn by `result_index`, which counts the prompts of one process
//! from 0, an interrupted one included (recorded in `interrupted-then-next`); the daemon binds
//! the batch it writes n-th to a process to [`turn_id`]`(n - 1)`, so a `result` of another
//! turn, a duplicate one included, settles nothing.

use descant_domain::ids::AgentTurnId;
use descant_domain::score::Permissions;
use descant_domain::turn::{Failure, FailureText, Outcome, ReportedEnd};
use serde_json::{Value, json};

use crate::{Delivery, Launch, Standing, batch_text};

/// The program, found on the daemon's `PATH`.
pub const PROGRAM: &str = "claude";

/// The name Descant's MCP server has in a worker's configuration, so that its tools are
/// `mcp__descant__<tool>`.
pub const TOOLS_SERVER: &str = "descant";

pub use crate::DescantTools;

/// The value of `--mcp-config`: Descant's server alone, as JSON.
fn mcp_config(tools: &DescantTools<'_>) -> String {
    json!({
        "mcpServers": {
            TOOLS_SERVER: {
                "type": "stdio",
                "command": tools.program,
                "args": tools.server_args(),
                "env": {"DESCANT_STATE_DIR": tools.state_dir},
            }
        }
    })
    .to_string()
}

/// The tools a worker never gets: Claude Code's own sub-agents (REQ-005).
const SUB_AGENT_TOOLS: [&str; 2] = ["Agent", "Task"];

/// The versions this Descant was tested with: its transcripts were recorded from them, and the
/// tests against the real agent passed on them (RISK-002).
pub const TESTED: &[&str] = &["2.1.337", "2.1.341", "2.1.346"];

/// The versions known to break Descant, each with the reason.
pub const BREAKING: &[(&str, &str)] = &[];

/// The variables a Claude Code session sets for the processes it runs (observed in 2.1.337; the
/// last three since 2.1.339), which a worker started from one must not inherit: a worker is no
/// part of the Human's session, and some of them, such as its messaging token, would let the
/// worker reach that session. The Human's own settings, such as `CLAUDE_CONFIG_DIR` or a login
/// token, are kept, so the list is named one by one rather than matched by prefix.
pub const SESSION_VARIABLES: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS",
    "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING",
];

/// The argument that makes `claude` print its version and end.
pub const VERSION_ARG: &str = "--version";

/// The version in what `claude --version` printed, such as `2.1.337 (Claude Code)`: its first
/// word, when that is a version number.
#[must_use]
pub fn read_version(printed: &str) -> Option<String> {
    let first = printed.split_whitespace().next()?;
    crate::is_version(first).then(|| first.to_owned())
}

/// How `version` stands: breaking when `breaking` lists it, tested when [`TESTED`] does, and
/// untested otherwise.
#[must_use]
pub fn standing(version: &str, breaking: &[(&str, &'static str)]) -> Standing {
    crate::standing(version, TESTED, breaking)
}

/// The sub-agent tools a worker listed when its session started; none, when the launch
/// arguments kept them out as they should.
#[must_use]
pub fn sub_agent_tools(started: &Started) -> Vec<&str> {
    started
        .tools
        .iter()
        .map(String::as_str)
        .filter(|tool| SUB_AGENT_TOOLS.contains(tool))
        .collect()
}

/// The command that starts a Claude Code worker: stream-json both ways, no session kept on disk,
/// none of the Human's settings, hooks or MCP servers, Descant's tools allowed, no sub-agents,
/// and the permission behaviour the role's score chose. `model` is the Human's choice for the
/// role; without one, the agent's default is used. `card_file` names the 0600 file holding the
/// worker's role card, added to Claude Code's own system prompt (D-015), so the card is never in
/// the process's arguments.
#[must_use]
pub fn launch(
    model: Option<&str>,
    permissions: Permissions,
    tools: &DescantTools<'_>,
    card_file: Option<&str>,
) -> Launch {
    launch_as(model, permissions, tools, card_file, false)
}

/// The Git commands a writer refusing prompts runs without asking: enough to commit in its
/// copy and look at what it did (FEAT-004 design, "A writer's launch").
pub const WRITER_GIT: [&str; 5] = [
    "Bash(git add:*)",
    "Bash(git commit:*)",
    "Bash(git status:*)",
    "Bash(git diff:*)",
    "Bash(git log:*)",
];

/// The command that starts a Claude Code worker of a writing role, in its copy: as [`launch`],
/// and, when its role refuses prompts, edits accepted (`--permission-mode acceptEdits`) and
/// [`WRITER_GIT`] allowed, so it commits without asking; any other prompt is still refused. A
/// role that allows every prompt is launched as [`launch`] launches it.
#[must_use]
pub fn launch_writer(
    model: Option<&str>,
    permissions: Permissions,
    tools: &DescantTools<'_>,
    card_file: Option<&str>,
) -> Launch {
    launch_as(model, permissions, tools, card_file, true)
}

fn launch_as(
    model: Option<&str>,
    permissions: Permissions,
    tools: &DescantTools<'_>,
    card_file: Option<&str>,
    writer: bool,
) -> Launch {
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        // Only the working repository's settings, and none of its hooks.
        "--setting-sources",
        "project",
        "--settings",
        r#"{"disableAllHooks": true}"#,
        // Only the MCP servers Descant names: its own.
        "--strict-mcp-config",
    ]
    .map(str::to_owned)
    .to_vec();
    // Allowed by the server's name, every tool of it, so a refusing role is never asked.
    args.extend([
        "--mcp-config".to_owned(),
        mcp_config(tools),
        "--allowedTools".to_owned(),
        format!("mcp__{TOOLS_SERVER}"),
    ]);
    let commits_unasked = writer && permissions == Permissions::Refuse;
    // Each its own argument after the server's: a rule holds a space.
    if commits_unasked {
        args.extend(WRITER_GIT.map(str::to_owned));
    }
    args.extend(["--disallowedTools".to_owned(), SUB_AGENT_TOOLS.join(" ")]);
    match permissions {
        // What would prompt is denied at once, and the turn goes on.
        Permissions::Refuse => {
            args.extend(["--permission-prompts".into(), "none".into()]);
            if commits_unasked {
                args.extend(["--permission-mode".into(), "acceptEdits".into()]);
            }
        }
        Permissions::Allow => {
            args.extend(["--permission-mode".into(), "bypassPermissions".into()]);
        }
    }
    if let Some(model) = model {
        args.extend(["--model".into(), model.to_owned()]);
    }
    if let Some(card_file) = card_file {
        args.extend(["--append-system-prompt-file".into(), card_file.to_owned()]);
    }
    Launch {
        program: PROGRAM.to_owned(),
        args,
    }
}

/// A batch as the line to write to the worker's input: one user message, ending in a newline.
#[must_use]
pub fn batch_line(mails: &[Delivery<'_>]) -> String {
    let message = json!({
        "type": "user",
        "message": {"role": "user", "content": batch_text(mails)},
    });
    format!("{message}\n")
}

/// The id to bind the turn of the batch written `index`-th (from 0) to one worker process: the
/// `result_index` its `result` will carry.
#[must_use]
pub fn turn_id(index: u64) -> AgentTurnId {
    AgentTurnId::new(index.to_string())
}

/// What one line of the worker's output means to Descant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The worker's session started (`system`/`init`); it comes again with each turn.
    Started(Started),
    /// A turn ended, as the agent reported it. A `result` without a `result_index` names no
    /// turn: it settles none that is bound, and is never a completion.
    TurnEnded(ReportedEnd),
    /// During the open turn, the agent said it is retrying its provider (`system`/`api_retry`),
    /// in its words (FEAT-004/WP-001).
    ProviderWaiting(FailureText),
    /// The agent was refused a tool that would have prompted (`system`/`permission_denied`).
    /// Only the tool's name is kept: its input is the agent's text, which the team record
    /// does not take.
    PermissionDenied { tool: String },
    /// A line that is not one JSON object. It settles nothing.
    Unreadable,
    /// Anything else: the agent's text, tool calls, rate-limit notes and the like.
    Other,
}

/// What a worker says of itself when its session starts, for the checks at start (WP-020).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub version: Option<String>,
    pub model: Option<String>,
    pub tools: Vec<String>,
    /// The sub-agent types the agent lists.
    pub agents: Vec<String>,
    pub mcp_servers: Vec<String>,
}

/// Reads one line of the worker's output.
#[must_use]
pub fn read_line(line: &str) -> Event {
    let Ok(Value::Object(event)) = serde_json::from_str::<Value>(line) else {
        return Event::Unreadable;
    };
    let text = |key: &str| event.get(key).and_then(Value::as_str);
    match (text("type"), text("subtype")) {
        (Some("result"), subtype) => {
            let agent_turn = event
                .get("result_index")
                .and_then(Value::as_u64)
                .map(turn_id);
            let outcome = match outcome(subtype, event.get("is_error"), text("terminal_reason")) {
                Outcome::Completed if agent_turn.is_none() => Outcome::Failed,
                outcome => outcome,
            };
            let failure = (outcome == Outcome::Failed).then(|| failure_of(&event));
            Event::TurnEnded(ReportedEnd {
                agent_turn,
                outcome,
                failure,
            })
        }
        (Some("system"), Some("api_retry")) => {
            let status = event
                .get("error_status")
                .and_then(Value::as_u64)
                .map_or_else(|| "no status".to_owned(), |s| format!("status {s}"));
            let words = format!(
                "{} ({status}), attempt {} of {}",
                text("error").unwrap_or("an error"),
                event.get("attempt").and_then(Value::as_u64).unwrap_or(0),
                event
                    .get("max_retries")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            );
            Event::ProviderWaiting(FailureText::new(&words))
        }
        (Some("system"), Some("init")) => Event::Started(Started {
            version: text("claude_code_version").map(str::to_owned),
            model: text("model").map(str::to_owned),
            tools: strings(event.get("tools"), None),
            agents: strings(event.get("agents"), None),
            mcp_servers: strings(event.get("mcp_servers"), Some("name")),
        }),
        (Some("system"), Some("permission_denied")) => Event::PermissionDenied {
            tool: text("tool_name").unwrap_or("an unnamed tool").to_owned(),
        },
        _ => Event::Other,
    }
}

/// The class and words of a failed `result`: its `result` text, the provider's when its
/// `terminal_reason` is `api_error` with no status (unreachable) or a status of 500 and above
/// (529 overloaded), as WP-001 recorded. Any other, a token limit or a 4xx included, is not.
fn failure_of(event: &serde_json::Map<String, Value>) -> Failure {
    let words = event
        .get("result")
        .and_then(Value::as_str)
        .or_else(|| event.get("subtype").and_then(Value::as_str))
        .unwrap_or("a failed result");
    let api_error = event.get("terminal_reason").and_then(Value::as_str) == Some("api_error");
    let status = event.get("api_error_status");
    let provider =
        api_error && status.is_none_or(|s| s.is_null() || s.as_u64().is_some_and(|s| s >= 500));
    if provider {
        Failure::provider(words)
    } else {
        Failure::other(words)
    }
}

/// How a `result` ended its turn. Only `success` with `is_error: false` and `terminal_reason:
/// completed` completed it; anything else, a missing field or one of another type included,
/// did not.
fn outcome(subtype: Option<&str>, is_error: Option<&Value>, terminal: Option<&str>) -> Outcome {
    let completed = subtype == Some("success")
        && is_error == Some(&Value::Bool(false))
        && terminal == Some("completed");
    if completed {
        Outcome::Completed
    } else if terminal.is_some_and(|reason| reason.starts_with("aborted")) {
        // An interrupt: `aborted_streaming`, or `aborted_tools` during a tool call.
        Outcome::Interrupted
    } else {
        Outcome::Failed
    }
}

/// The strings of a JSON array, or of `field` in each of its objects; what is neither is
/// left out.
fn strings(array: Option<&Value>, field: Option<&str>) -> Vec<String> {
    let items = array
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    items
        .iter()
        .filter_map(|item| match field {
            None => item.as_str(),
            Some(field) => item.get(field).and_then(Value::as_str),
        })
        .map(str::to_owned)
        .collect()
}
