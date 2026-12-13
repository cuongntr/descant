//! Codex as a worker: `codex app-server` speaking JSON-RPC on stdio (FEAT-002 design, "Workers";
//! observed in `docs/research/turn-events-codex.md`).
//!
//! Unlike Claude Code, Codex is driven by requests and answers in both directions. Descant
//! asks: `initialize`, then `thread/start` for one ephemeral thread, then `config/read` and
//! `mcpServerStatus/list` to check what the worker runs with, then one `turn/start` per batch.
//! Codex asks too: for approvals, which are refused, and a few things a worker never needs,
//! which are refused as well.
//!
//! [`Session`] keeps Descant's side of that conversation and does no input or output of its
//! own: it gives the lines to write and reads the lines the worker wrote. The daemon only
//! carries them. A batch is bound to the `turn.id` of its `turn/start` answer, and only a
//! `turn/completed` of the session's thread naming that id settles it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use descant_domain::ids::AgentTurnId;
use descant_domain::score::Permissions;
use descant_domain::turn::{Failure, FailureText, Outcome, ReportedEnd};
use serde_json::{Map, Value, json};

use crate::{Delivery, DescantTools, Launch, Standing, batch_text};

/// The program, found on the daemon's `PATH`.
pub const PROGRAM: &str = "codex";

/// The name Descant's MCP server has in a worker's configuration.
pub const TOOLS_SERVER: &str = "descant";

/// The versions this Descant was tested with (RISK-002).
pub const TESTED: &[&str] = &["0.163.0"];

/// The versions known to break Descant, each with the reason.
pub const BREAKING: &[(&str, &str)] = &[];

/// The argument that makes `codex` print its version and end.
pub const VERSION_ARG: &str = "--version";

/// The settings a worker must run with, as `config/read` reports them: hooks off, app tools
/// off, sub-agents off (the design's "Workers" table).
const REQUIRED: [(&str, &str, bool); 4] = [
    ("features", "hooks", false),
    ("features", "apps", false),
    ("features", "multi_agent_v2", false),
    ("agents", "enabled", false),
];

/// The version in what `codex --version` printed, such as `codex-cli 0.163.0`: the word after
/// `codex-cli`, when that is a version number.
#[must_use]
pub fn read_version(printed: &str) -> Option<String> {
    let mut words = printed.split_whitespace();
    if words.next() != Some("codex-cli") {
        return None;
    }
    words
        .next()
        .filter(|word| crate::is_version(word))
        .map(str::to_owned)
}

/// How `version` stands: breaking when `breaking` lists it, tested when [`TESTED`] does, and
/// untested otherwise.
#[must_use]
pub fn standing(version: &str, breaking: &[(&str, &'static str)]) -> Standing {
    crate::standing(version, TESTED, breaking)
}

/// The names of the MCP servers a Codex `config.toml` defines (`[mcp_servers.<name>]`), so
/// that a worker can be started with each of them disabled. The Human's own file and the
/// working directory's `.codex/config.toml` are read this way.
///
/// # Errors
///
/// The parser's words, when `text` is not TOML.
pub fn mcp_servers_in(text: &str) -> Result<Vec<String>, String> {
    let document = text
        .parse::<toml_edit::Document<String>>()
        .map_err(|e| e.to_string())?;
    let Some(servers) = document
        .get("mcp_servers")
        .and_then(toml_edit::Item::as_table_like)
    else {
        return Ok(Vec::new());
    };
    Ok(servers.iter().map(|(name, _)| name.to_owned()).collect())
}

/// The command that starts a Codex worker: the app server on stdio, with hooks, app tools and
/// sub-agents off, every MCP server in `human_servers` disabled, and Descant's tools as the
/// `descant` server, whose tools run without asking. The model, the sandbox and the approval
/// policy are the thread's ([`Session::new`]).
#[must_use]
pub fn launch(tools: &DescantTools<'_>, human_servers: &[String]) -> Launch {
    let mut args: Vec<String> = vec!["app-server".into(), "--disable".into(), "hooks".into()];
    let mut set = |key: String, value: String| {
        args.push("-c".into());
        args.push(format!("{key}={value}"));
    };
    set("features.apps".into(), "false".into());
    set("agents.enabled".into(), "false".into());
    set("features.multi_agent_v2".into(), "false".into());
    for name in human_servers.iter().filter(|name| *name != TOOLS_SERVER) {
        set(format!("mcp_servers.{}.enabled", key(name)), "false".into());
    }
    let server = format!("mcp_servers.{TOOLS_SERVER}");
    set(format!("{server}.enabled"), "true".into());
    set(format!("{server}.command"), toml_string(tools.program));
    let server_args = tools.server_args().map(toml_string);
    set(
        format!("{server}.args"),
        format!("[{}]", server_args.join(", ")),
    );
    set(
        format!("{server}.env"),
        format!("{{DESCANT_STATE_DIR = {}}}", toml_string(tools.state_dir)),
    );
    set(
        format!("{server}.default_tools_approval_mode"),
        toml_string("approve"),
    );
    Launch {
        program: PROGRAM.to_owned(),
        args,
    }
}

/// A TOML basic string holding `text`: `"` and `\` escaped, and every control character, which
/// TOML takes only escaped (DEL included, which a JSON string would leave as it is).
fn toml_string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for c in text.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            '\r' => quoted.push_str("\\r"),
            c if c.is_control() => {
                let _ = write!(quoted, "\\u{:04X}", u32::from(c));
            }
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// A server's name as one key of a dotted `-c` path: bare when TOML allows it, quoted when not.
fn key(name: &str) -> String {
    let bare = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        name.to_owned()
    } else {
        toml_string(name)
    }
}

/// What the worker said of itself once its thread started: what [`Session`] asked with
/// `config/read` and `mcpServerStatus/list`, for the checks at start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Started {
    /// The thread's model.
    pub model: Option<String>,
    /// Each setting of [`REQUIRED`] as `config/read` gave it: `section.name`, and its value if
    /// it is a boolean.
    pub settings: Vec<(String, Option<bool>)>,
    /// Each MCP server in the worker's configuration, and whether it is enabled.
    pub configured_servers: Vec<(String, bool)>,
    /// The `descant` server's entry as configured, to compare with the launch.
    pub descant_server: Option<Value>,
    /// The MCP servers `mcpServerStatus/list` gives for the thread: every configured one,
    /// disabled ones included.
    pub servers: Vec<ServerStatus>,
    /// What of the two answers was not as Codex gives it, and so could not be checked.
    pub unreadable: Vec<String>,
}

/// One MCP server as `mcpServerStatus/list` gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerStatus {
    pub name: String,
    /// `connected`, `disabled`, `failed` and the like; `None` when not given.
    pub runtime_status: Option<String>,
    /// The names of the tools it offers.
    pub tools: Vec<String>,
}

/// The settings of [`REQUIRED`] that keep sub-agents out.
const SUB_AGENT_SETTINGS: [&str; 2] = ["features.multi_agent_v2", "agents.enabled"];

/// What a worker reported at start that would let it start a sub-agent: each sub-agent setting
/// not reported off. Empty when sub-agents are kept out. Codex lists no built-in tools, so these
/// settings stand for a tool list (the design's "Workers").
#[must_use]
pub fn sub_agents_open(started: &Started) -> Vec<String> {
    SUB_AGENT_SETTINGS
        .iter()
        .filter(|name| {
            !started
                .settings
                .iter()
                .any(|(listed, value)| listed == *name && *value == Some(false))
        })
        .map(|name| (*name).to_owned())
        .collect()
}

/// Why a worker must not go on with what it reported at start: a setting that is not as
/// launched, or an MCP server other than Descant's. Empty when all is as it should be.
#[must_use]
pub fn refusals(started: &Started, tools: &DescantTools<'_>) -> Vec<String> {
    let mut wrong = started.unreadable.clone();
    for (name, value) in &started.settings {
        let (section, setting) = name.split_once('.').unwrap_or((name, ""));
        let required = REQUIRED
            .iter()
            .find(|(s, n, _)| *s == section && *n == setting)
            .map(|(_, _, v)| *v);
        if *value != required {
            wrong.push(format!("`{name}` is {value:?}, not {required:?}"));
        }
    }
    for (section, setting, _) in REQUIRED {
        let name = format!("{section}.{setting}");
        if !started.settings.iter().any(|(listed, _)| *listed == name) {
            wrong.push(format!("`{name}` was not reported"));
        }
    }
    for (name, enabled) in &started.configured_servers {
        if *enabled && name != TOOLS_SERVER {
            wrong.push(format!("the MCP server `{name}` is enabled"));
        }
    }
    for server in &started.servers {
        let disabled = server.runtime_status.as_deref() == Some("disabled");
        if server.name != TOOLS_SERVER && (!disabled || !server.tools.is_empty()) {
            wrong.push(format!(
                "the MCP server `{}` is {} with {} tool(s)",
                server.name,
                server.runtime_status.as_deref().unwrap_or("of no status"),
                server.tools.len()
            ));
        }
    }
    let descant = started.servers.iter().find(|s| s.name == TOOLS_SERVER);
    let status = descant.and_then(|s| s.runtime_status.as_deref());
    if !matches!(status, Some("connected" | "starting")) {
        wrong.push(format!(
            "the MCP server `{TOOLS_SERVER}` is {}",
            status.unwrap_or("not listed")
        ));
    }
    if !started
        .descant_server
        .as_ref()
        .is_some_and(|entry| as_launched(entry, tools))
    {
        wrong.push(format!(
            "the MCP server `{TOOLS_SERVER}` is not the one Descant launched it with"
        ));
    }
    wrong
}

/// Whether the `descant` server's configured `entry` is the launch's: its command, arguments and
/// environment, enabled, with its tools approved, each of them there; any other setting, such
/// as a tool filter or a URL, must be unset.
fn as_launched(entry: &Value, tools: &DescantTools<'_>) -> bool {
    let Some(entry) = entry.as_object() else {
        return false;
    };
    let launched = json!({
        "command": tools.program,
        "args": tools.server_args(),
        "env": {"DESCANT_STATE_DIR": tools.state_dir},
        "enabled": true,
        "default_tools_approval_mode": "approve",
    });
    entry.iter().all(|(key, value)| match launched.get(key) {
        Some(expected) => value == expected,
        // Where the server runs: Codex's own default.
        None if key == "environment_id" => value.is_null() || value == "local",
        None => value.is_null(),
    }) && launched
        .as_object()
        .is_some_and(|launched| launched.keys().all(|key| entry.contains_key(key)))
}

/// The class and words of a Codex error: its `message`, with its `additionalDetails`. The
/// provider's, by the `codexErrorInfo` WP-001 recorded: `serverOverloaded`, and
/// `responseStreamDisconnected` (the network, or the provider at capacity). Any other, a token
/// limit included, is not.
fn failure_of(error: &Value) -> Failure {
    let text = |key: &str| error.get(key).and_then(Value::as_str);
    let words = match (text("message"), text("additionalDetails")) {
        (Some(message), Some(details)) => format!("{message} ({details})"),
        (Some(message), None) => message.to_owned(),
        (None, Some(details)) => details.to_owned(),
        (None, None) => "an error without a message".to_owned(),
    };
    let info = error.get("codexErrorInfo");
    let provider = info.and_then(Value::as_str) == Some("serverOverloaded")
        || info
            .and_then(Value::as_object)
            .is_some_and(|info| info.contains_key("responseStreamDisconnected"));
    if provider {
        Failure::provider(&words)
    } else {
        Failure::other(&words)
    }
}

/// What one line of the worker's output means to Descant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The thread started and the worker answered both checks: [`refusals`] says whether it
    /// may go on. Only then does [`Session::deliver`] write a batch.
    Started(Started),
    /// The worker could not start its session: an error answer to `initialize`,
    /// `thread/start` or a check, or an answer without what it must hold.
    NotStarted(String),
    /// `turn/start` was answered with the turn's id: the open turn is bound to it.
    Bound(AgentTurnId),
    /// `turn/start` was answered with an error, or without a turn id: nothing is bound, and
    /// the open turn ends unfinished (design, "Mail lifecycle"). With the error's class and
    /// words when it was an error (FEAT-004/WP-021).
    NotBound(String, Option<Failure>),
    /// During the open turn, the agent said it is retrying its provider (an `error`
    /// notification with `willRetry: true`), in its words (FEAT-004/WP-001).
    ProviderWaiting(FailureText),
    /// A turn ended, as the agent reported it.
    TurnEnded(ReportedEnd),
    /// The worker asked for something Descant refuses: an approval, or anything else a worker
    /// is not given. The answer is among the lines to write. Only the kind of request is kept:
    /// its detail is the agent's text, which the team record does not take.
    Refused { request: String },
    /// The worker used a sub-agent tool, which its launch arguments should have kept out.
    SubAgentUsed,
    /// A line that is not one JSON object. It settles nothing.
    Unreadable,
    /// Anything else: the agent's text, items, status changes, and messages of other threads.
    Other,
}

/// What reading one line gave: its events in order, and the lines to write in answer.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Read {
    pub events: Vec<Event>,
    pub replies: Vec<String>,
}

/// Why [`Session::deliver`] wrote nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReady {
    /// The thread has not started, or its checks are not answered yet.
    Starting,
    /// A `turn/start` is not answered yet, or its turn has not ended.
    TurnOpen,
}

/// A request Descant sent and has not had an answer to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Initialize,
    ThreadStart,
    ConfigRead,
    ServerList,
    TurnStart,
}

/// Where the turn of the last batch stands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Turn {
    /// None is open: a batch may be written.
    None,
    /// `turn/start` is written and not answered yet.
    Asked,
    /// Open, with the id its answer gave.
    Bound(String),
}

/// Descant's side of one worker's JSON-RPC conversation.
#[derive(Debug)]
pub struct Session {
    next_id: u64,
    asked: BTreeMap<u64, Asked>,
    cwd: String,
    thread_params: Value,
    /// The sandbox the thread's answer must report, for a writer whose role refuses
    /// permissions.
    sandbox_expected: Option<Value>,
    thread: Option<String>,
    started: Started,
    /// Both checks answered and reported: a batch may be written.
    ready: bool,
    /// The turn the last batch was given to.
    turn: Turn,
    /// The `turn/completed` messages read before the `turn/start` answer, given out in order
    /// after the bind.
    early_ends: Vec<Value>,
    /// The turn ids answers have given, so that none binds twice.
    bound_ids: BTreeSet<String>,
    /// The session could not start: it never becomes ready.
    failed: bool,
}

impl Session {
    /// A session for a worker in `cwd`, with `model` (the agent's default when `None`) and the
    /// role's permission behaviour; and the line that opens it, `initialize`. The thread starts
    /// once `initialize` is answered.
    ///
    /// `refuse`: the read-only sandbox and the `untrusted` approval policy, so whatever is not
    /// a plain read asks, and every request is refused. `allow`: `never` with the
    /// `danger-full-access` sandbox.
    ///
    /// `card` is the worker's role card, given on the worker's input as the thread's
    /// `developerInstructions`, added to Codex's own (D-015); `baseInstructions` is left unset.
    #[must_use]
    pub fn new(
        cwd: &str,
        model: Option<&str>,
        permissions: Permissions,
        card: Option<&str>,
    ) -> (Self, String) {
        Self::open(cwd, None, model, permissions, card)
    }

    /// A session for a worker of a writing role in its copy's working tree `cwd`, whose Git
    /// directory is `git_dir` (D-011), as [`Session::new`] opens one, but when its role refuses
    /// permissions: the `workspace-write` sandbox with `git_dir` as its one writable root
    /// besides `cwd`, `/tmp` and `$TMPDIR` not writable, no network, and the `never` approval
    /// policy, so it commits in its copy without asking (FEAT-004 design, "A writer's launch").
    /// The thread's answer must report that sandbox exactly, or the session does not start.
    /// A role that allows every prompt is opened as [`Session::new`] opens it.
    #[must_use]
    pub fn new_writer(
        cwd: &str,
        git_dir: &str,
        model: Option<&str>,
        permissions: Permissions,
        card: Option<&str>,
    ) -> (Self, String) {
        Self::open(cwd, Some(git_dir), model, permissions, card)
    }

    fn open(
        cwd: &str,
        git_dir: Option<&str>,
        model: Option<&str>,
        permissions: Permissions,
        card: Option<&str>,
    ) -> (Self, String) {
        let (approval, sandbox) = match (permissions, git_dir) {
            (Permissions::Refuse, None) => ("untrusted", "read-only"),
            (Permissions::Refuse, Some(_)) => ("never", "workspace-write"),
            (Permissions::Allow, _) => ("never", "danger-full-access"),
        };
        let mut thread_params = json!({
            "cwd": cwd,
            "ephemeral": true,
            "approvalPolicy": approval,
            "sandbox": sandbox,
        });
        let mut sandbox_expected = None;
        if let (Permissions::Refuse, Some(git_dir)) = (permissions, git_dir) {
            // Each setting named, so none of the Human's configuration widens it.
            thread_params["config"] = json!({
                "sandbox_workspace_write": {
                    "writable_roots": [git_dir],
                    "network_access": false,
                    "exclude_slash_tmp": true,
                    "exclude_tmpdir_env_var": true,
                }
            });
            sandbox_expected = Some(json!({
                "type": "workspaceWrite",
                "writableRoots": [git_dir],
                "networkAccess": false,
                "excludeSlashTmp": true,
                "excludeTmpdirEnvVar": true,
            }));
        }
        if let Some(model) = model {
            thread_params["model"] = model.into();
        }
        if let Some(card) = card {
            thread_params["developerInstructions"] = card.into();
        }
        let mut session = Self {
            next_id: 1,
            asked: BTreeMap::new(),
            cwd: cwd.to_owned(),
            thread_params,
            sandbox_expected,
            thread: None,
            started: Started::default(),
            ready: false,
            turn: Turn::None,
            early_ends: Vec::new(),
            bound_ids: BTreeSet::new(),
            failed: false,
        };
        let first = session.request(
            Asked::Initialize,
            "initialize",
            &json!({"clientInfo": {"name": "descant", "version": env!("CARGO_PKG_VERSION")}}),
        );
        (session, first)
    }

    /// The thread's id, once it started.
    #[must_use]
    pub fn thread(&self) -> Option<&str> {
        self.thread.as_deref()
    }

    /// Whether a batch may be given now, before any is offered.
    ///
    /// # Errors
    ///
    /// [`NotReady`] while the session is starting or a turn is open.
    pub fn can_deliver(&self) -> Result<(), NotReady> {
        if self.thread.is_none() || !self.ready {
            return Err(NotReady::Starting);
        }
        if self.turn != Turn::None {
            return Err(NotReady::TurnOpen);
        }
        Ok(())
    }

    /// The `turn/start` line that gives `mails` to the worker, ending in a newline. The batch's
    /// turn is bound by the answer ([`Event::Bound`]).
    ///
    /// # Errors
    ///
    /// [`NotReady`] while the session is starting or a turn is open: a worker is never given a
    /// batch while a turn is open, since `turn/start` would then steer the open turn.
    pub fn deliver(&mut self, mails: &[Delivery<'_>]) -> Result<String, NotReady> {
        self.can_deliver()?;
        let thread = self.thread.clone().ok_or(NotReady::Starting)?;
        let params = json!({
            "threadId": thread,
            "input": [{"type": "text", "text": batch_text(mails)}],
        });
        let line = self.request(Asked::TurnStart, "turn/start", &params);
        self.turn = Turn::Asked;
        Ok(line)
    }

    /// Reads one line of the worker's output.
    pub fn read(&mut self, line: &str) -> Read {
        let mut read = Read::default();
        let Ok(Value::Object(message)) = serde_json::from_str::<Value>(line) else {
            read.events.push(Event::Unreadable);
            return read;
        };
        let method = message.get("method").and_then(Value::as_str);
        match (method, message.get("id")) {
            // An answer to Descant.
            (None, Some(id)) => self.answered(id, &message, &mut read),
            // A request of the worker's.
            (Some(method), Some(id)) => {
                let (event, reply) = refuse(method, id);
                read.events.push(event);
                read.replies.push(reply);
            }
            (Some(method), None) => {
                let event = self.notified(method, message.get("params"));
                read.events.push(event);
            }
            (None, None) => read.events.push(Event::Other),
        }
        read
    }

    fn answered(&mut self, id: &Value, message: &Map<String, Value>, read: &mut Read) {
        let Some(asked) = id.as_u64().and_then(|id| self.asked.remove(&id)) else {
            read.events.push(Event::Other);
            return;
        };
        let failure = message.get("error").map(failure_of);
        let result = match (message.get("result"), message.get("error")) {
            (Some(result), None) => Ok(result),
            (_, Some(error)) => Err(error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("an error without a message")
                .to_owned()),
            (None, None) => Err("an answer with neither a result nor an error".to_owned()),
        };
        match asked {
            Asked::TurnStart => {
                let bound = result.and_then(|result| {
                    let id = result
                        .pointer("/turn/id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .ok_or_else(|| "an answer without a turn id".to_owned())?;
                    if self.bound_ids.contains(id) {
                        // A late end of the earlier turn could otherwise settle this one.
                        return Err(format!("the turn id {id}, which an earlier turn had"));
                    }
                    Ok(id.to_owned())
                });
                match bound {
                    Ok(turn) => {
                        self.bound_ids.insert(turn.clone());
                        self.turn = Turn::Bound(turn.clone());
                        read.events.push(Event::Bound(AgentTurnId::new(turn)));
                        for end in std::mem::take(&mut self.early_ends) {
                            let event = self.turn_completed(Some(&end));
                            read.events.push(event);
                        }
                    }
                    Err(why) => {
                        self.turn = Turn::None;
                        self.early_ends.clear();
                        read.events
                            .push(Event::NotBound(format!("`turn/start` got {why}"), failure));
                    }
                }
            }
            Asked::Initialize | Asked::ThreadStart | Asked::ConfigRead | Asked::ServerList => {
                match result {
                    Ok(result) => self.starting(asked, result, read),
                    Err(why) => self.not_started(format!("{}: {why}", asked.method()), read),
                }
            }
        }
    }

    /// An answer on the way to [`Event::Started`].
    fn starting(&mut self, asked: Asked, result: &Value, read: &mut Read) {
        match asked {
            Asked::Initialize => {
                read.replies.push(line(&json!({"method": "initialized"})));
                let params = self.thread_params.clone();
                let request = self.request(Asked::ThreadStart, "thread/start", &params);
                read.replies.push(request);
            }
            Asked::ThreadStart => {
                let Some(thread) = result.pointer("/thread/id").and_then(Value::as_str) else {
                    self.not_started("thread/start: an answer without a thread id".into(), read);
                    return;
                };
                if let Some(why) = self.sandbox_not_asked(result) {
                    self.not_started(why, read);
                    return;
                }
                self.thread = Some(thread.to_owned());
                self.started.model = result
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let cwd = self.cwd.clone();
                let config = self.request(Asked::ConfigRead, "config/read", &json!({"cwd": cwd}));
                let servers = self.request(
                    Asked::ServerList,
                    "mcpServerStatus/list",
                    &json!({"threadId": thread, "detail": "toolsAndAuthOnly"}),
                );
                read.replies.extend([config, servers]);
            }
            Asked::ConfigRead => {
                let config = result.get("config").unwrap_or(&Value::Null);
                if !config.is_object() {
                    self.started
                        .unreadable
                        .push("`config/read` gave no configuration".into());
                }
                self.started.settings = REQUIRED
                    .iter()
                    .map(|(section, name, _)| {
                        let value = config
                            .get(section)
                            .and_then(|s| s.get(name))
                            .and_then(Value::as_bool);
                        (format!("{section}.{name}"), value)
                    })
                    .collect();
                let servers = match config.get("mcp_servers") {
                    None | Some(Value::Null) => None,
                    Some(Value::Object(servers)) => Some(servers),
                    Some(_) => {
                        self.started
                            .unreadable
                            .push("`config/read` gave `mcp_servers` that is not a table".into());
                        None
                    }
                };
                self.started.configured_servers = servers
                    .into_iter()
                    .flatten()
                    .map(|(name, entry)| {
                        // A server is enabled unless it says `enabled = false`.
                        let enabled = entry.get("enabled").and_then(Value::as_bool) != Some(false);
                        (name.clone(), enabled)
                    })
                    .collect();
                self.started.descant_server = servers.and_then(|s| s.get(TOOLS_SERVER)).cloned();
            }
            Asked::ServerList => {
                let Some(data) = result.get("data").and_then(Value::as_array) else {
                    self.started
                        .unreadable
                        .push("`mcpServerStatus/list` gave no list".into());
                    return self.check_answered(asked, read);
                };
                if !result.get("nextCursor").is_none_or(Value::is_null) {
                    self.started
                        .unreadable
                        .push("`mcpServerStatus/list` gave only part of the list".into());
                }
                for server in data {
                    let text = |key: &str| server.get(key).and_then(Value::as_str);
                    match (text("name"), tool_names(server.get("tools"))) {
                        (Some(name), Some(tools)) => self.started.servers.push(ServerStatus {
                            name: name.to_owned(),
                            runtime_status: text("runtimeStatus").map(str::to_owned),
                            tools,
                        }),
                        _ => self.started.unreadable.push(
                            "`mcpServerStatus/list` gave a server without a name or tools".into(),
                        ),
                    }
                }
            }
            Asked::TurnStart => {}
        }
        self.check_answered(asked, read);
    }

    /// Why the sandbox `thread/start`'s answer reports is not the one a writer asked for, if it
    /// is not.
    fn sandbox_not_asked(&self, result: &Value) -> Option<String> {
        let expected = self.sandbox_expected.as_ref()?;
        let given = result.get("sandbox").unwrap_or(&Value::Null);
        (given != expected)
            .then(|| format!("thread/start: the sandbox is {given}, not the writer's {expected}"))
    }

    /// Once both checks are answered, and nothing failed on the way, the session is started.
    fn check_answered(&mut self, asked: Asked, read: &mut Read) {
        let checked = !self.asked.values().any(|a| {
            matches!(
                a,
                Asked::Initialize | Asked::ThreadStart | Asked::ConfigRead | Asked::ServerList
            )
        });
        if matches!(asked, Asked::ConfigRead | Asked::ServerList) && checked && !self.failed {
            self.ready = true;
            read.events.push(Event::Started(self.started.clone()));
        }
    }

    /// The session cannot start, for good: it is never ready, whatever answers come after.
    fn not_started(&mut self, why: String, read: &mut Read) {
        self.failed = true;
        read.events.push(Event::NotStarted(why));
    }

    fn notified(&mut self, method: &str, params: Option<&Value>) -> Event {
        let thread = params
            .and_then(|p| p.get("threadId"))
            .and_then(Value::as_str);
        // Only this session's thread counts; Codex may run others of its own.
        if thread.is_none() || thread != self.thread.as_deref() {
            return Event::Other;
        }
        match method {
            "turn/completed" => {
                if self.turn == Turn::Asked {
                    // Read before its `turn/start` answer: given out after the bind, in order.
                    self.early_ends.push(params.cloned().unwrap_or(Value::Null));
                    return Event::Other;
                }
                self.turn_completed(params)
            }
            "item/started" | "item/completed" => {
                let kind = params
                    .and_then(|p| p.pointer("/item/type"))
                    .and_then(Value::as_str);
                if matches!(kind, Some("collabAgentToolCall" | "subAgentActivity")) {
                    Event::SubAgentUsed
                } else {
                    Event::Other
                }
            }
            "error" if params.and_then(|p| p.get("willRetry")) == Some(&Value::Bool(true)) => {
                let error = params.and_then(|p| p.get("error")).unwrap_or(&Value::Null);
                Event::ProviderWaiting(failure_of(error).text)
            }
            _ => Event::Other,
        }
    }

    /// A `turn/completed` of this session's thread. Only `status: completed` with no error
    /// completed the turn. One that names no turn is never a completion: it ends the open turn
    /// as failed, since the worker's thread ended a turn and none is left to wait for.
    fn turn_completed(&mut self, params: Option<&Value>) -> Event {
        let turn = params.and_then(|p| p.get("turn"));
        let named = turn
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty());
        let Some(named) = named else {
            let open = match &self.turn {
                Turn::Bound(open) => Some(AgentTurnId::new(open.clone())),
                Turn::None | Turn::Asked => None,
            };
            if open.is_some() {
                self.turn = Turn::None;
            }
            return Event::TurnEnded(ReportedEnd {
                agent_turn: open,
                outcome: Outcome::Failed,
                failure: None,
            });
        };
        let agent_turn = Some(AgentTurnId::new(named));
        let status = turn.and_then(|t| t.get("status")).and_then(Value::as_str);
        let error = turn.and_then(|t| t.get("error"));
        let outcome = match status {
            Some("completed") if error.is_none_or(Value::is_null) => Outcome::Completed,
            Some("interrupted") => Outcome::Interrupted,
            _ => Outcome::Failed,
        };
        let failure = (outcome == Outcome::Failed)
            .then(|| error.filter(|e| !e.is_null()).map(failure_of))
            .flatten();
        // The turn given to the worker ends with its own completion; another id settles
        // nothing and leaves it open.
        if let (Turn::Bound(open), Some(ended)) = (&self.turn, &agent_turn)
            && open == ended.as_str()
        {
            self.turn = Turn::None;
        }
        Event::TurnEnded(ReportedEnd {
            agent_turn,
            outcome,
            failure,
        })
    }

    /// Tells the session the open turn ended without the worker's word: the daemon abandoned
    /// it. A later batch may then be written.
    pub fn turn_abandoned(&mut self) {
        self.turn = Turn::None;
        self.early_ends.clear();
    }

    fn request(&mut self, asked: Asked, method: &str, params: &Value) -> String {
        let id = self.next_id;
        self.next_id += 1;
        self.asked.insert(id, asked);
        line(&json!({"id": id, "method": method, "params": params}))
    }
}

impl Asked {
    fn method(self) -> &'static str {
        match self {
            Self::Initialize => "initialize",
            Self::ThreadStart => "thread/start",
            Self::ConfigRead => "config/read",
            Self::ServerList => "mcpServerStatus/list",
            Self::TurnStart => "turn/start",
        }
    }
}

/// The answer to a request of the worker's: every one is refused. Approvals are declined, so
/// the turn goes on (observed); what a worker is never given is answered with an error.
fn refuse(method: &str, id: &Value) -> (Event, String) {
    let result = match method {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            Some(json!({"decision": "decline"}))
        }
        "execCommandApproval" | "applyPatchApproval" => Some(json!({"decision": "denied"})),
        "item/permissions/requestApproval" => Some(json!({"permissions": {}, "scope": "turn"})),
        "mcpServer/elicitation/request" => Some(json!({"action": "decline", "content": null})),
        _ => None,
    };
    let reply = match result {
        Some(result) => json!({"id": id, "result": result}),
        None => json!({
            "id": id,
            "error": {"code": -32601, "message": "a Descant worker is not given this"},
        }),
    };
    let request = match method {
        "item/commandExecution/requestApproval" | "execCommandApproval" => "running a command",
        "item/fileChange/requestApproval" | "applyPatchApproval" => "changing files",
        "item/permissions/requestApproval" => "more permissions",
        "mcpServer/elicitation/request" => "input for an MCP server",
        "item/tool/requestUserInput" => "input from the user",
        _ => "something else",
    };
    let event = Event::Refused {
        request: format!("{request} (`{}`)", printable(method)),
    };
    (event, line(&reply))
}

/// `method` as the team record may hold it: Codex's own method names are short and plain, so
/// anything else is cut to its first characters of that kind.
fn printable(method: &str) -> String {
    method
        .chars()
        .take(64)
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
        .collect()
}

/// The tool names in an MCP server's `tools`: an object keyed by name, as Codex gives it, or a
/// list of names, as the recordings keep it; `None` when it is neither.
fn tool_names(tools: Option<&Value>) -> Option<Vec<String>> {
    match tools? {
        Value::Object(by_name) => Some(by_name.keys().cloned().collect()),
        Value::Array(list) => list
            .iter()
            .map(|tool| tool.as_str().map(str::to_owned))
            .collect(),
        _ => None,
    }
}

/// `message` as one line of JSON-RPC, ending in a newline.
fn line(message: &Value) -> String {
    let mut message = message.clone();
    if let Value::Object(fields) = &mut message {
        fields.insert("jsonrpc".into(), "2.0".into());
    }
    format!("{message}\n")
}
