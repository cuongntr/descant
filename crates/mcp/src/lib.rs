//! The MCP server that gives Claude Code and Codex workers Descant's tools (FEAT-002 design,
//! "Agent tools"; D-005). The agent starts `descant mcp --credential-file <path>` and speaks
//! MCP to it over stdio: JSON-RPC 2.0, one message per line.
//!
//! The server keeps nothing of its own. It lists the tools `protocol` defines, and makes each
//! call as one call of the control channel, reading the worker's credential file and connecting
//! to the daemon anew each time: a call after the daemon restarted, or after the worker was
//! stopped and its credential deleted, is decided by what is true then.
//!
//! MCP itself is answered here ([`serve`]); reaching the daemon is behind [`Daemon`], so the
//! framing can be tested without one.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use descant_client::{Client, ClientError, read_credential};
use descant_protocol::tools::{Tool, ToolError};
use descant_protocol::{Refusal, StateDir};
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

/// Where a tool call goes: the daemon, in [`Connected`].
pub trait Daemon {
    /// Makes `tool`'s call with `arguments`, and answers with the method's result.
    ///
    /// # Errors
    ///
    /// [`ToolError`] when the call is refused or cannot be made.
    fn call(&mut self, tool: Tool, arguments: Value) -> Result<Value, ToolError>;
}

/// The daemon of a state directory, reached as the participant whose credential is in a file.
#[derive(Debug)]
pub struct Connected {
    state: StateDir,
    credential_file: PathBuf,
}

impl Connected {
    /// The daemon of `state`, as the participant of `credential_file`.
    #[must_use]
    pub fn new(state: StateDir, credential_file: PathBuf) -> Self {
        Self {
            state,
            credential_file,
        }
    }
}

impl Daemon for Connected {
    fn call(&mut self, tool: Tool, arguments: Value) -> Result<Value, ToolError> {
        // The daemon first: when it is down, that is the answer, whatever became of the file.
        let mut client = Client::connect(&self.state, "mcp").map_err(|e| tool_error(&e))?;
        let credential = read_credential(&self.credential_file).map_err(|e| tool_error(&e))?;
        let call = tool
            .call(arguments, credential)
            .map_err(|message| ToolError {
                refusal: None,
                message,
            })?;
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
        if let Some(answer) = answer(&line, daemon) {
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
    }
    Ok(())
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
            result(
                &id,
                &json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "descant", "version": env!("CARGO_PKG_VERSION")},
                }),
            )
        }
        "ping" => result(&id, &json!({})),
        "tools/list" => {
            let tools: Vec<Value> = Tool::ALL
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
            let Some(tool) = Tool::named(name) else {
                return Some(error(
                    &id,
                    code::INVALID_PARAMS,
                    &format!("no tool `{name}`; the tools are team, send and start"),
                ));
            };
            let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
            result(&id, &called(daemon.call(tool, arguments)))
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

/// Serves the tools on stdin and stdout, as `descant mcp --credential-file <path>`.
///
/// # Errors
///
/// When stdin cannot be read or stdout written.
pub fn run(state: StateDir, credential_file: PathBuf) -> io::Result<()> {
    let mut daemon = Connected::new(state, credential_file);
    serve(io::stdin().lock(), io::stdout().lock(), &mut daemon)
}
