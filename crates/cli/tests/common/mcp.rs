//! A `descant mcp` server, spoken to as a coding agent speaks to it.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

/// A `descant mcp` process, past `initialize`.
pub struct Mcp {
    pub child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
    /// The `_meta` of each tool call, as Codex gives its session id; none when `null`.
    pub meta: Value,
    /// The notifications the server sent, in their order, until taken.
    pub notices: Vec<Value>,
    /// The `initialize` answer's result.
    pub initialized: Value,
}

impl Mcp {
    /// Runs `command`, a `descant mcp` or what runs one on its stdin and stdout, and speaks
    /// MCP's `initialize` to it as a client named `test`.
    pub fn spawn(command: Command) -> Self {
        Self::spawn_as(command, "test")
    }

    /// [`Mcp::spawn`], as the client `client` names itself in `initialize`'s `clientInfo`,
    /// such as Claude Code's `claude-code`.
    pub fn spawn_as(mut command: Command, client: &str) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut mcp = Self {
            child,
            input,
            output,
            next: 1,
            meta: Value::Null,
            notices: Vec::new(),
            initialized: Value::Null,
        };
        let init = mcp.request(
            "initialize",
            &json!({"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": client, "version": "0"}}),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "descant", "{init}");
        mcp.initialized = init["result"].clone();
        mcp.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        mcp
    }

    pub fn send(&mut self, message: &Value) {
        writeln!(self.input, "{message}").unwrap();
        self.input.flush().unwrap();
    }

    pub fn request(&mut self, method: &str, params: &Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let answer = self.read();
            if answer.get("id").is_none() && answer.get("method").is_some() {
                self.notices.push(answer);
                continue;
            }
            assert_eq!(answer["id"], id, "{answer}");
            return answer;
        }
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
    }

    /// How many `notifications/tools/list_changed` the server sent since the last asked, taking
    /// every notification; a `ping` first, so that one sent after the last answer is read too.
    pub fn list_changes(&mut self) -> usize {
        let _ = self.request("ping", &json!({}));
        let taken = std::mem::take(&mut self.notices);
        taken
            .iter()
            .filter(|n| n["method"] == "notifications/tools/list_changed")
            .count()
    }

    /// Calls `tool`: its result, or its error, each as the JSON of its text.
    pub fn call(&mut self, tool: &str, arguments: &Value) -> Result<Value, Value> {
        let mut params = json!({"name": tool, "arguments": arguments});
        if !self.meta.is_null() {
            params["_meta"] = self.meta.clone();
        }
        let answer = self.request("tools/call", &params);
        let result = &answer["result"];
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        if result["isError"] == true {
            Err(text)
        } else {
            Ok(text)
        }
    }

    /// The refusal code of `tool`'s call, which must be refused.
    pub fn refused(&mut self, tool: &str, arguments: &Value) -> String {
        let error = self.call(tool, arguments).unwrap_err();
        error["refusal"]
            .as_str()
            .unwrap_or_else(|| panic!("no refusal code: {error}"))
            .to_owned()
    }

    /// The names `tools/list` gives, in its order.
    pub fn tools(&mut self) -> Vec<String> {
        let listed = self.request("tools/list", &json!({}));
        listed["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("{listed}"))
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
