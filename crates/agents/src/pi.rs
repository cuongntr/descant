//! pi as a worker: `pi --mode rpc` with Descant's extension (FEAT-002 design, "Workers";
//! observed in `docs/research/turn-events-pi.md` and the transcripts of 1.8.0 in
//! `tests/transcripts/pi`).
//!
//! A batch is one `prompt` command, written only while no run is open. pi answers it with a
//! `response`, then streams the run's events; the run ends with `agent_settled`, which carries
//! no prompt id, so the session keeps the one open turn and settles it. The turn completed only
//! when `agent_settled` says `aborted: false` and the run's last assistant message stopped with
//! `stop`: a run the provider failed settles with `aborted: false` too, its last message stopped
//! with `error`. Each turn is bound to an id the session counts, as for Claude Code.
//!
//! Descant's extension asks before each call of a tool that does more than read, when the
//! worker's role refuses permissions; the session answers no, and every other dialog cancelled.

use descant_domain::ids::AgentTurnId;
use descant_domain::score::Permissions;
use descant_domain::turn::{Failure, FailureText, Outcome, ReportedEnd};
use serde_json::{Value, json};

use crate::{Delivery, Launch, Standing, batch_text};

/// The program, found on the daemon's `PATH`.
pub const PROGRAM: &str = "pi";

/// The argument that makes `pi` print its version and end.
pub const VERSION_ARG: &str = "--version";

/// The versions this Descant was tested with: its transcripts were recorded from them, and the
/// tests against the real agent passed on them (RISK-002).
pub const TESTED: &[&str] = &["1.8.0", "1.9.0"];

/// The versions known to break Descant, each with the reason.
pub const BREAKING: &[(&str, &str)] = &[];

/// Descant's extension, built from `adapters/pi` (D-008). The daemon writes it to a file the
/// worker loads with `-e`.
pub const EXTENSION: &str = include_str!("../../../adapters/pi/dist/descant-pi.js");

/// The title of the question Descant's extension asks before a tool call, when the role refuses
/// permissions.
pub const PERMISSION_TITLE: &str = "descant: permission";

/// pi's own tools a worker is given, its default ones, in place of any selection the Human's
/// settings make. Its `--tools` names them, then Descant's tools the daemon chose for the
/// worker's role, which an allowlist must name for pi to give them.
pub const OWN_TOOLS: &str = "read,bash,edit,write";

/// The variables pi sets for the commands its tools run (pi 1.8.0's
/// `docs/environment-variables.md`), which a worker started from one must not inherit.
pub const SESSION_VARIABLES: &[&str] = &[
    "PI_CODING_AGENT",
    "PI_SESSION_ID",
    "PI_SESSION_FILE",
    "PI_PROVIDER",
    "PI_MODEL",
    "PI_REASONING_LEVEL",
];

/// The version in what `pi --version` printed, such as `1.8.0`: its first word, when that is a
/// version number.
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

/// Where a pi worker finds Descant: the extension file, its credential file and the state
/// directory, all absolute.
#[derive(Debug, Clone, Copy)]
pub struct Paths<'a> {
    pub extension: &'a str,
    pub credential_file: &'a str,
    pub state_dir: &'a str,
    /// The 0600 file holding the worker's role card, which pi reads and adds to its own system
    /// prompt (D-015); `None` for none.
    pub card_file: Option<&'a str>,
    /// Descant's tools the worker lists, their names joined by commas, chosen by the daemon
    /// from its role: pi's `--tools` names them, and the extension registers only them.
    pub tools: &'a str,
}

/// The value of a worker's `--tools`: pi's own tools, then Descant's of `paths`.
#[must_use]
pub fn tools(paths: &Paths<'_>) -> String {
    if paths.tools.is_empty() {
        OWN_TOOLS.to_owned()
    } else {
        format!("{OWN_TOOLS},{}", paths.tools)
    }
}

/// The command that starts a pi worker: RPC on stdio, no session kept on disk, none of the
/// Human's extensions (pi's built-in ones, its MCP support among them, included), skills,
/// prompt templates, themes, MCP servers or project-local files, Descant's extension, and pi's
/// tools with Descant's. `model` is the Human's choice for the role, as pi takes it
/// (`provider/id`, with `:<thinking>` if wanted); without one, pi's default is used.
#[must_use]
pub fn launch(model: Option<&str>, paths: &Paths<'_>) -> Launch {
    let mut args: Vec<String> = [
        "--mode",
        "rpc",
        "--no-session",
        "--no-extensions",
        "--no-skills",
        "--no-prompt-templates",
        "--no-themes",
        "--no-mcp",
        "--no-approve",
        "--offline",
    ]
    .map(str::to_owned)
    .to_vec();
    args.extend(["-e".into(), paths.extension.to_owned()]);
    args.extend(["--tools".into(), tools(paths)]);
    if let Some(model) = model {
        args.extend(["--model".into(), model.to_owned()]);
    }
    if let Some(card_file) = paths.card_file {
        args.extend(["--append-system-prompt".into(), card_file.to_owned()]);
    }
    Launch {
        program: PROGRAM.to_owned(),
        args,
    }
}

/// The variables the extension reads, for the worker's environment: where the daemon is, the
/// worker's credential file, the tools it registers, and whether its role refuses permissions.
#[must_use]
pub fn environment(paths: &Paths<'_>, permissions: Permissions) -> Vec<(String, String)> {
    let permissions = match permissions {
        Permissions::Refuse => "refuse",
        Permissions::Allow => "allow",
    };
    [
        ("DESCANT_STATE_DIR", paths.state_dir),
        ("DESCANT_CREDENTIAL_FILE", paths.credential_file),
        ("DESCANT_TOOLS", paths.tools),
        ("DESCANT_PERMISSIONS", permissions),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect()
}

/// The variables of a worker of a writing role, in its copy: [`environment`]'s, and
/// `DESCANT_WRITER=1`, by which Descant's extension lets a writer whose role refuses
/// permissions edit, write and run one plain `git add`, `commit`, `status`, `diff` or `log`
/// without asking; every other call is still asked and refused (FEAT-004 design, "A writer's
/// launch"). The variable is read once, as pi loads the extension, so nothing the worker runs
/// changes it.
#[must_use]
pub fn writer_environment(paths: &Paths<'_>, permissions: Permissions) -> Vec<(String, String)> {
    let mut env = environment(paths, permissions);
    env.push(("DESCANT_WRITER".to_owned(), "1".to_owned()));
    env
}

/// The id the turn of the prompt written `index`-th (from 0) to one worker process is bound to.
#[must_use]
pub fn turn_id(index: u64) -> AgentTurnId {
    AgentTurnId::new(index.to_string())
}

/// The `prompt` command's id for the prompt written `index`-th (from 0): `descant-1` for the
/// first.
fn prompt_id(index: u64) -> String {
    format!("descant-{}", index + 1)
}

/// What one line of the worker's output means to Descant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The open turn's run settled, as the agent reported it.
    TurnEnded(ReportedEnd),
    /// pi started no run for the open prompt: why. Nothing more will end the turn.
    NotStarted(String),
    /// During the open turn, pi said it retries its provider (`auto_retry_start`), in its words
    /// (FEAT-004/WP-001).
    ProviderWaiting(FailureText),
    /// Descant's extension asked before a call of `tool`, which was refused. The answer is
    /// among the lines to write. Only the tool's name is kept.
    Refused { tool: String },
    /// A line that is not one JSON object. It settles nothing.
    Unreadable,
    /// Anything else: the agent's text, tool calls, other dialogs (cancelled), a settle with no
    /// turn open.
    Other,
}

/// What reading one line gave: what it means, and the line to write in answer, if any. pi's
/// records are one event each, unlike Codex's messages.
#[derive(Debug, PartialEq, Eq)]
pub struct Read {
    pub event: Event,
    pub reply: Option<String>,
}

/// The prompt whose run is open.
#[derive(Debug)]
struct Open {
    id: String,
    turn: AgentTurnId,
    /// How the run's last assistant message stopped, so far.
    last_stop: Option<String>,
    /// Its error, when it stopped with one.
    last_error: Option<String>,
}

/// One worker's session: the prompts written, and the one open, if any.
#[derive(Debug, Default)]
pub struct Session {
    written: u64,
    open: Option<Open>,
}

/// Why [`Session::deliver`] wrote nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// A run is open: a prompt now would be queued into it.
    TurnOpen,
}

impl Session {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a batch may be written now.
    ///
    /// # Errors
    ///
    /// [`Busy::TurnOpen`] while a run is open.
    pub fn can_deliver(&self) -> Result<(), Busy> {
        match self.open {
            Some(_) => Err(Busy::TurnOpen),
            None => Ok(()),
        }
    }

    /// The line that gives `mails` to the worker as one prompt, and the id its turn is bound to.
    ///
    /// # Errors
    ///
    /// [`Busy::TurnOpen`] while a run is open.
    pub fn deliver(&mut self, mails: &[Delivery<'_>]) -> Result<(String, AgentTurnId), Busy> {
        self.can_deliver()?;
        let index = self.written;
        self.written += 1;
        let id = prompt_id(index);
        let turn = turn_id(index);
        let line = json!({"id": id, "type": "prompt", "message": batch_text(mails)});
        self.open = Some(Open {
            id,
            turn: turn.clone(),
            last_stop: None,
            last_error: None,
        });
        Ok((format!("{line}\n"), turn))
    }

    /// Reads one line of the worker's output.
    pub fn read(&mut self, line: &str) -> Read {
        let Ok(Value::Object(record)) = serde_json::from_str::<Value>(line) else {
            return Read {
                event: Event::Unreadable,
                reply: None,
            };
        };
        let event = match text(&record, "type") {
            Some("response") if text(&record, "command") == Some("prompt") => {
                self.answered(&record)
            }
            Some("message_end") => self.message_ended(record.get("message")),
            Some("agent_settled") => self.settled(record.get("aborted")),
            Some("auto_retry_start") if self.open.is_some() => {
                let words = text(&record, "errorMessage").unwrap_or("an error");
                Event::ProviderWaiting(FailureText::new(words))
            }
            Some("extension_ui_request") => return dialog(&record),
            _ => Event::Other,
        };
        Read { event, reply: None }
    }

    /// Keeps how an assistant message of the open run stopped.
    fn message_ended(&mut self, message: Option<&Value>) -> Event {
        let role = message.and_then(|m| m.get("role")).and_then(Value::as_str);
        if let (Some("assistant"), Some(open)) = (role, &mut self.open) {
            let field = |key: &str| {
                message
                    .and_then(|m| m.get(key))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            };
            open.last_stop = field("stopReason");
            open.last_error = field("errorMessage");
        }
        Event::Other
    }

    /// The answer to a `prompt`: the open prompt's, when it started no run, ends it.
    fn answered(&mut self, record: &serde_json::Map<String, Value>) -> Event {
        let id = record.get("id").and_then(Value::as_str);
        let Some(open) = &self.open else {
            return Event::Other;
        };
        if id != Some(open.id.as_str()) {
            return Event::Other;
        }
        let success = record.get("success") == Some(&Value::Bool(true));
        let disposition = record
            .get("data")
            .and_then(|d| d.get("disposition"))
            .and_then(Value::as_str);
        if success && disposition == Some("started") {
            return Event::Other;
        }
        self.open = None;
        let why = if success {
            format!(
                "pi answered the prompt `{}`, not `started`",
                disposition.unwrap_or("with no disposition")
            )
        } else {
            let error = record
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("no reason");
            format!("pi refused the prompt: {error}")
        };
        Event::NotStarted(why)
    }

    /// The end of the open turn's run, if one is open: completed only when not aborted and its
    /// last assistant message stopped with `stop`.
    fn settled(&mut self, aborted: Option<&Value>) -> Event {
        let Some(open) = self.open.take() else {
            return Event::Other;
        };
        let outcome = match (aborted, open.last_stop.as_deref()) {
            (Some(Value::Bool(true)), _) | (_, Some("aborted")) => Outcome::Interrupted,
            (Some(Value::Bool(false)), Some("stop")) => Outcome::Completed,
            _ => Outcome::Failed,
        };
        let failure = (outcome == Outcome::Failed && open.last_stop.as_deref() == Some("error"))
            .then(|| failure_of(open.last_error.as_deref().unwrap_or("an error")));
        Event::TurnEnded(ReportedEnd {
            agent_turn: Some(open.turn),
            outcome,
            failure,
        })
    }
}

/// The class of a pi error, by its words, as WP-001 recorded them: an HTTP status of 500 and
/// above (`503: …`), the provider saying it is overloaded, or a connection that failed
/// (`Connection error.: connect ECONNREFUSED …`). Any other, a token limit included, is not.
fn failure_of(words: &str) -> Failure {
    let status = words
        .split(':')
        .next()
        .and_then(|s| s.trim().parse::<u16>().ok());
    let lower = words.to_lowercase();
    let provider = status.is_some_and(|s| s >= 500)
        || lower.contains("overloaded")
        || lower.contains("connection error")
        || lower.contains("econnrefused");
    if provider {
        Failure::provider(words)
    } else {
        Failure::other(words)
    }
}

/// What a dialog of the worker's extension is answered: Descant's permission question no, and
/// any other dialog cancelled; a notification nothing.
fn dialog(record: &serde_json::Map<String, Value>) -> Read {
    let other = |reply| Read {
        event: Event::Other,
        reply,
    };
    let Some(id) = text(record, "id") else {
        return other(None);
    };
    match text(record, "method") {
        Some("confirm") if text(record, "title") == Some(PERMISSION_TITLE) => {
            let reply = json!({"type": "extension_ui_response", "id": id, "confirmed": false});
            // The tool's name, as the extension gave it; anything else is not kept.
            let tool = text(record, "message")
                .filter(|m| !m.is_empty() && m.len() <= 64)
                .filter(|m| {
                    m.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                })
                .unwrap_or("a tool");
            Read {
                event: Event::Refused {
                    tool: tool.to_owned(),
                },
                reply: Some(format!("{reply}\n")),
            }
        }
        Some("select" | "confirm" | "input" | "editor") => {
            let reply = json!({"type": "extension_ui_response", "id": id, "cancelled": true});
            other(Some(format!("{reply}\n")))
        }
        _ => other(None),
    }
}

/// The text field `key` of `record`, if it is text.
fn text<'a>(record: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    record.get(key).and_then(Value::as_str)
}
