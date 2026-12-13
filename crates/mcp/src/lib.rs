//! The MCP server that gives Claude Code and Codex workers Descant's tools (FEAT-002 design,
//! "Agent tools"; D-005). The agent starts `descant mcp --credential-file <path> --tools
//! <names>` and speaks MCP to it over stdio: JSON-RPC 2.0, one message per line. The tools are
//! those the daemon chose at the worker's launch from its role (FEAT-004 design, "Tools and
//! commands").
//!
//! The server keeps nothing of its own. It lists the tools `protocol` defines, and makes each
//! call as one call of the control channel, reading the worker's credential file and connecting
//! to the daemon anew each time: a call after the daemon restarted, or after the worker was
//! stopped and its credential deleted, is decided by what is true then.
//!
//! MCP itself is answered here ([`serve`]); reaching the daemon is behind [`Daemon`], so the
//! framing can be tested without one.
//!
//! With `--attended` (FEAT-003 design, "Attending") the server is an attended session's, the
//! Human's own Claude Code or Codex session: it makes each call as that session, with the
//! registration key read from the state directory at each call and the session as the agent
//! names it: Codex's session id from each call's `_meta`, or for Claude Code, which gives its
//! server none, the `claude` process the server runs under ([`Attended`]).
//!
//! Its work tools follow the FEAT-004 design's decision 5. Claude Code takes a changed tool
//! list: to it the server lists [`Tool::ATTENDED`] while the session attends a team with work
//! rules and [`Tool::ATTENDED_BASE`] otherwise, learning which from the daemon at each
//! `tools/list` and after each call, and sends `notifications/tools/list_changed` when that
//! changes. Codex does not (CHG-002): to it, and to any client that does not name itself Claude
//! Code at `initialize`, the server lists [`Tool::ATTENDED`] always, and the daemon refuses each
//! work call `work_not_allowed` in a conversation-only team or before the session attends one.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use descant_client::{Client, ClientError, read_credential};
use descant_protocol::tools::{By, Tool, ToolError};
use descant_protocol::{
    Call, Credential, NoArgs, ReadScore, Refusal, SessionAgent, SessionCaller, SessionState,
    StateDir,
};
use serde_json::{Value, json};

/// The MCP versions this server speaks, newest first. Their tools are the same: a list, and a
/// call answered with text.
pub const MCP_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// JSON-RPC's own error codes, as MCP uses them.
mod code {
    pub const PARSE: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
}

/// Where a tool call goes: the daemon, in [`Connected`] or [`Attended`].
pub trait Daemon {
    /// The tools this server serves now.
    fn tools(&self) -> &[Tool];

    /// Takes the client's `initialize` params, and answers whether this server tells the client
    /// when its tools change. A worker's never change.
    fn client(&mut self, params: &Value) -> bool {
        let _ = params;
        false
    }

    /// Learns again which tools to serve, and answers whether they changed since [`Daemon::tools`]
    /// last answered. A worker's never change.
    fn refresh(&mut self) -> bool {
        false
    }

    /// Makes `tool`'s call with `arguments`, and answers with the method's result. `meta` is
    /// the call's `_meta`, `null` when it has none.
    ///
    /// # Errors
    ///
    /// [`ToolError`] when the call is refused or cannot be made.
    fn call(&mut self, tool: Tool, arguments: Value, meta: &Value) -> Result<Value, ToolError>;
}

/// The daemon of a state directory, reached as the participant whose credential is in a file.
#[derive(Debug)]
pub struct Connected {
    state: StateDir,
    credential_file: PathBuf,
    tools: Vec<Tool>,
}

impl Connected {
    /// The daemon of `state`, as the participant of `credential_file`, serving `tools`.
    #[must_use]
    pub fn new(state: StateDir, credential_file: PathBuf, tools: Vec<Tool>) -> Self {
        Self {
            state,
            credential_file,
            tools,
        }
    }
}

impl Daemon for Connected {
    fn tools(&self) -> &[Tool] {
        &self.tools
    }

    fn call(&mut self, tool: Tool, arguments: Value, _meta: &Value) -> Result<Value, ToolError> {
        // The daemon first: when it is down, that is the answer, whatever became of the file.
        let mut client = Client::connect(&self.state, "mcp").map_err(|e| tool_error(&e))?;
        let credential = read_credential(&self.credential_file).map_err(|e| tool_error(&e))?;
        let call = tool
            .call(arguments, &By::Worker(credential))
            .map_err(fault)?;
        make(&mut client, call)
    }
}

/// What the server of an attended session needs of the `descant` binary for `found`: reading a
/// score as `descant team found` does, and starting the daemon, which only `found` does.
pub trait Founding {
    /// The score `score` names, a shipped score's name or a score file's path: its name, text
    /// and prompt files' texts, once checked.
    ///
    /// # Errors
    ///
    /// What is wrong, in words.
    fn read_score(&self, score: &str) -> Result<ReadScore, String>;

    /// Starts the daemon of `state`, writing nothing to stdout, which is MCP's.
    ///
    /// # Errors
    ///
    /// Why it did not start, in words.
    fn start_daemon(&self, state: &StateDir) -> Result<(), String>;
}

/// The daemon of a state directory, reached as an attended session.
pub struct Attended<'a> {
    state: StateDir,
    founding: &'a dyn Founding,
    /// The session's working directory, the server's: a team it founds runs there.
    directory: String,
    /// Whether the client takes a changed tool list: Claude Code, named so at `initialize`.
    changing: bool,
    /// Whether the session attends a team with work rules, as last learned from the daemon.
    work: bool,
}

impl std::fmt::Debug for Attended<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attended")
            .field("state", &self.state)
            .field("directory", &self.directory)
            .field("changing", &self.changing)
            .field("work", &self.work)
            .finish_non_exhaustive()
    }
}

impl<'a> Attended<'a> {
    /// The daemon of `state`, as the session this server serves, working in `directory`.
    #[must_use]
    pub fn new(state: StateDir, founding: &'a dyn Founding, directory: String) -> Self {
        Self {
            state,
            founding,
            directory,
            changing: false,
            work: false,
        }
    }

    /// Whether the session attends a team with work rules, asked of the daemon as Claude Code's
    /// session; `None` when that cannot be learned, the daemon being down among others.
    fn attends_work(&self) -> Option<bool> {
        let by = self.session(&Value::Null).ok()?;
        let mut client = Client::connect_within(&self.state, "mcp", CONNECT_WITHIN).ok()?;
        client.answers_within(CONNECT_WITHIN).ok()?;
        let state = client
            .call(Call::SessionRegister(by.authenticated(NoArgs {})))
            .ok()?;
        serde_json::from_value::<SessionState>(state)
            .ok()
            .map(|state| state.work)
    }

    /// The session making a call with `meta`: Codex's, by the session id in `_meta`; otherwise
    /// Claude Code's, by this server's parent, the `claude` process.
    fn session(&self, meta: &Value) -> Result<By, ToolError> {
        let key = registration_key(&self.state)?;
        let codex = match meta
            .get("sessionId")
            .or_else(|| meta.get("x-codex-turn-metadata")?.get("session_id"))
        {
            None => None,
            Some(Value::String(id)) if !id.is_empty() => Some(id.as_str()),
            // Named, but not by an id: no session, rather than Claude Code's by the parent.
            Some(_) => {
                return Err(ToolError {
                    refusal: Some(Refusal::NotRegistered),
                    message: "the call's `_meta` names its session by no id".to_owned(),
                });
            }
        };
        let caller = match codex {
            Some(id) => SessionCaller {
                key,
                agent: SessionAgent::Codex,
                session_id: Some(id.to_owned()),
                process: None,
                directory: self.directory.clone(),
                codex_home: descant_protocol::codex_home_of_env(),
                codex_program: descant_protocol::codex_program_of_env(),
            },
            None => SessionCaller {
                key,
                agent: SessionAgent::ClaudeCode,
                session_id: None,
                process: Some(std::os::unix::process::parent_id()),
                directory: self.directory.clone(),
                codex_home: None,
                codex_program: None,
            },
        };
        Ok(By::Session(caller))
    }

    fn found(&self, by: &By, arguments: Value) -> Result<Value, ToolError> {
        found(&self.state, self.founding, by, arguments, &self.directory)
    }
}

/// The registration key of `state`, which every call of an attended session carries.
///
/// # Errors
///
/// `not_registered` when there is none: Descant is not set up.
pub fn registration_key(state: &StateDir) -> Result<Credential, ToolError> {
    let key = std::fs::read_to_string(state.attended_key()).map_err(|_| ToolError {
        refusal: Some(Refusal::NotRegistered),
        message: "Descant is not set up for this session: it has no registration key; \
                  `descant setup` sets it up"
            .to_owned(),
    })?;
    Ok(Credential::new(&key))
}

/// The tool `found` of the attended session `by`: reads the score, starts the daemon when none
/// runs, and founds the team in `directory`, the session's working directory; the session then
/// attends it. pi's extension calls it through `descant pi-found`.
///
/// # Errors
///
/// [`ToolError`] when the score cannot be read, the daemon cannot be started, or the call is
/// refused.
pub fn found(
    state: &StateDir,
    founding: &dyn Founding,
    by: &By,
    arguments: Value,
    directory: &str,
) -> Result<Value, ToolError> {
    let params = Tool::found_params(arguments).map_err(fault)?;
    let score = founding.read_score(&params.score).map_err(fault)?;
    let mut client = match connect(state) {
        Err(e) if e.refusal == Some(Refusal::DaemonUnreachable) => {
            founding.start_daemon(state).map_err(fault)?;
            connect(state)?
        }
        connected => connected?,
    };
    let call = Tool::found(by, params, score, directory.to_owned());
    make(&mut client, call)
}

impl Daemon for Attended<'_> {
    fn tools(&self) -> &[Tool] {
        if self.work || !self.changing {
            &Tool::ATTENDED
        } else {
            &Tool::ATTENDED_BASE
        }
    }

    fn client(&mut self, params: &Value) -> bool {
        self.changing = params
            .get("clientInfo")
            .and_then(|info| info.get("name"))
            .and_then(Value::as_str)
            == Some(CLAUDE_CODE_CLIENT);
        self.changing
    }

    fn refresh(&mut self) -> bool {
        if !self.changing {
            return false;
        }
        // Unknown, the daemon being down among others: the list stays as it is, and a work
        // tool's call then answers `daemon_unreachable` (INV-009).
        match self.attends_work() {
            Some(work) if work != self.work => {
                self.work = work;
                true
            }
            Some(_) | None => false,
        }
    }

    fn call(&mut self, tool: Tool, arguments: Value, meta: &Value) -> Result<Value, ToolError> {
        let by = self.session(meta)?;
        if tool == Tool::Found {
            return self.found(&by, arguments);
        }
        // Only `found` starts the daemon: every other tool finds it absent.
        let mut client = connect(&self.state)?;
        let call = tool.call(arguments, &by).map_err(fault)?;
        if tool == Tool::Team {
            // A session attending nothing is told the Human's open teams, to attend one.
            let register = Call::SessionRegister(by.authenticated(NoArgs {}));
            let state = make(&mut client, register)?;
            let attends = serde_json::from_value::<SessionState>(state.clone())
                .map_err(|e| fault(format!("the daemon's answer to session.register: {e}")))?
                .attends;
            if attends.is_none() {
                return Ok(state);
            }
        }
        make(&mut client, call)
    }
}

/// The answer of an attended pi session's `found`, as `descant pi-found` prints it for Descant's
/// extension in pi: `{"result": …}` or `{"error": …}`. `input` is the call, as JSON: the
/// session's `session_id`, `process` and `directory`, and the tool's `arguments`.
#[must_use]
pub fn pi_found(state: &StateDir, founding: &dyn Founding, input: &str) -> Value {
    let answer = (|| {
        let mut input: Value =
            serde_json::from_str(input).map_err(|e| fault(format!("reading the call: {e}")))?;
        let text_of = |name: &str| {
            input[name]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| fault(format!("reading the call: no `{name}`")))
        };
        let session_id = text_of("session_id")?;
        let directory = text_of("directory")?;
        let process = input["process"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok())
            .ok_or_else(|| fault("reading the call: no `process`".to_owned()))?;
        let by = By::Session(SessionCaller {
            key: registration_key(state)?,
            agent: SessionAgent::Pi,
            session_id: Some(session_id),
            process: Some(process),
            directory: directory.clone(),
            codex_home: None,
            codex_program: None,
        });
        let arguments = input["arguments"].take();
        found(state, founding, &by, arguments, &directory)
    })();
    match answer {
        Ok(result) => json!({ "result": result }),
        Err(error) => json!({ "error": error }),
    }
}

/// A tool's arguments, or what `found` needs, at fault.
fn fault(message: String) -> ToolError {
    ToolError {
        refusal: None,
        message,
    }
}

/// The daemon of `state`, reached as an attended session's server: connected, and `hello`
/// answered, within a second, or taken as absent (design, "When the daemon is down"); its
/// calls are then given the usual time, since a `start` runs the agent.
fn connect(state: &StateDir) -> Result<Client, ToolError> {
    let mut client =
        Client::connect_within(state, "mcp", CONNECT_WITHIN).map_err(|e| tool_error(&e))?;
    client
        .answers_within(descant_client::ANSWER_TIMEOUT)
        .map_err(|e| tool_error(&e))?;
    Ok(client)
}

/// How long an attended session's server waits to reach the daemon.
const CONNECT_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// The name Claude Code gives itself in `initialize`'s `clientInfo`: the one client known to
/// take a changed tool list (FEAT-004/WP-001).
pub const CLAUDE_CODE_CLIENT: &str = "claude-code";

/// Makes `call` and answers with its result.
fn make(client: &mut Client, call: Call) -> Result<Value, ToolError> {
    client.call(call).map_err(|e| match e {
        // The request may have reached the daemon before it stopped answering.
        ClientError::Io(e) => ToolError {
            refusal: Some(Refusal::DaemonUnreachable),
            message: format!(
                "the daemon did not answer ({e}): it may have stopped while serving this \
                     call. Once it runs again, a `send` given again with the same client_id is \
                     recorded at most once"
            ),
        },
        other => tool_error(&other),
    })
}

/// What an agent is told of a failed call: the refusal's code when there is one, the same the
/// CLI gets.
#[must_use]
pub fn tool_error(e: &ClientError) -> ToolError {
    match e {
        ClientError::Refused { refusal, message } => ToolError {
            refusal: Some(*refusal),
            message: message.clone(),
        },
        ClientError::Fault { .. }
        | ClientError::Unsafe(_)
        | ClientError::Io(_)
        | ClientError::Protocol(_) => ToolError {
            refusal: None,
            message: e.to_string(),
        },
    }
}

/// Serves MCP on `input` and `output` until `input` ends, making each tool call through
/// `daemon`.
///
/// # Errors
///
/// When `input` cannot be read or `output` written.
pub fn serve(
    input: impl BufRead,
    mut output: impl Write,
    daemon: &mut dyn Daemon,
) -> io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let called = is_call(&line);
        if let Some(answer) = answer(&line, daemon) {
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
        // A call may have changed the team the session attends, and with it the tools listed.
        if called && daemon.refresh() {
            let changed = json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"});
            writeln!(output, "{changed}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// Whether `line` is a `tools/call` request.
fn is_call(line: &str) -> bool {
    serde_json::from_str::<Value>(line)
        .ok()
        .and_then(|message| message.get("method")?.as_str().map(|m| m == "tools/call"))
        .unwrap_or(false)
}

/// The answer to one line, if it is a request; a notification or a response gets none.
fn answer(line: &str, daemon: &mut dyn Daemon) -> Option<Value> {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Some(error(&Value::Null, code::PARSE, "not JSON"));
    };
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // A response to a request of ours, of which there are none, or not a message at all.
        return message.get("id").is_none().then(|| {
            error(
                &Value::Null,
                code::INVALID_REQUEST,
                "not a JSON-RPC message",
            )
        });
    };
    // A notification, such as `notifications/initialized`, is not answered.
    let id = message.get("id")?.clone();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|v| MCP_VERSIONS.contains(v))
                .unwrap_or(MCP_VERSIONS[0]);
            let changes = daemon.client(&params);
            result(
                &id,
                &json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": changes}},
                    "serverInfo": {"name": "descant", "version": env!("CARGO_PKG_VERSION")},
                    // Descant's own text, not a team's: the agent reads it before a session
                    // attends any team (D-015). A card comes in the tools' results.
                    "instructions": descant_protocol::tools::INSTRUCTIONS,
                }),
            )
        }
        "ping" => result(&id, &json!({})),
        "tools/list" => {
            // Listed as the daemon says now; nothing to tell, since the client is listing.
            daemon.refresh();
            let tools: Vec<Value> = daemon
                .tools()
                .iter()
                .map(|tool| {
                    json!({
                        "name": tool.name(),
                        "description": tool.description(),
                        "inputSchema": tool.input_schema(),
                    })
                })
                .collect();
            result(&id, &json!({"tools": tools}))
        }
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let Some(tool) = Tool::named(daemon.tools(), name) else {
                let names: Vec<&str> = daemon.tools().iter().map(|t| t.name()).collect();
                return Some(error(
                    &id,
                    code::INVALID_PARAMS,
                    &format!("no tool `{name}`; the tools are {}", names.join(", ")),
                ));
            };
            let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
            let meta = params.get("_meta").cloned().unwrap_or(Value::Null);
            result(&id, &called(daemon.call(tool, arguments, &meta)))
        }
        other => error(
            &id,
            code::METHOD_NOT_FOUND,
            &format!("this server does not serve `{other}`"),
        ),
    })
}

/// A tool call's result in MCP's form: the method's result, or the error, as JSON text.
fn called(outcome: Result<Value, ToolError>) -> Value {
    let (text, is_error) = match outcome {
        Ok(value) => (value.to_string(), false),
        Err(e) => (json!(e).to_string(), true),
    };
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

fn result(id: &Value, result: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Serves `tools` on stdin and stdout, as `descant mcp --credential-file <path> --tools <names>`.
///
/// # Errors
///
/// When stdin cannot be read or stdout written.
pub fn run(state: StateDir, credential_file: PathBuf, tools: Vec<Tool>) -> io::Result<()> {
    let mut daemon = Connected::new(state, credential_file, tools);
    serve(io::stdin().lock(), io::stdout().lock(), &mut daemon)
}

/// Serves an attended session's tools on stdin and stdout, as `descant mcp --attended`, in the
/// session's working directory, this process's.
///
/// # Errors
///
/// When the working directory, stdin or stdout cannot be used.
pub fn run_attended(state: StateDir, founding: &dyn Founding) -> io::Result<()> {
    let directory = std::env::current_dir()?.to_string_lossy().into_owned();
    let mut daemon = Attended::new(state, founding, directory);
    serve(io::stdin().lock(), io::stdout().lock(), &mut daemon)
}
