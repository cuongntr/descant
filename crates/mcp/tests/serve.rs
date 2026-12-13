//! MCP as an agent speaks it to `descant mcp`, with a stand-in for the daemon: the tools are
//! listed from `protocol`, and each call answers with the daemon's result or its refusal.

use descant_client::ClientError;
use descant_mcp::{Daemon, MCP_VERSIONS, serve, tool_error};
use descant_protocol::Refusal;
use descant_protocol::tools::{Tool, ToolError};
use serde_json::{Value, json};

/// Answers each call with what it was told, and keeps what it was asked.
#[derive(Default)]
struct StandIn {
    asked: Vec<(Tool, Value)>,
    answer: Option<Result<Value, ToolError>>,
}

impl Daemon for StandIn {
    fn tools(&self) -> &'static [Tool] {
        &Tool::WORKER
    }

    fn call(&mut self, tool: Tool, arguments: Value, _meta: &Value) -> Result<Value, ToolError> {
        self.asked.push((tool, arguments));
        self.answer.clone().expect("the test set an answer")
    }
}

/// Serves `lines` and gives back every answer.
fn session(daemon: &mut StandIn, lines: &[Value]) -> Vec<Value> {
    let input: String = lines.iter().map(|l| l.to_string() + "\n").collect();
    let mut output = Vec::new();
    serve(input.as_bytes(), &mut output, daemon).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[allow(clippy::needless_pass_by_value)] // `json!` takes it by value
fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

#[test]
fn initialize_agrees_a_version_and_offers_tools() {
    let mut daemon = StandIn::default();
    let asked = |version: &str| json!({"protocolVersion": version, "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}});
    let answers = session(
        &mut daemon,
        &[
            request(1, "initialize", asked("2025-06-18")),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            request(2, "initialize", asked("1999-01-01")),
            request(3, "ping", json!({})),
        ],
    );
    assert_eq!(
        answers.len(),
        3,
        "a notification is not answered: {answers:?}"
    );
    assert_eq!(answers[0]["id"], 1);
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        answers[0]["result"]["capabilities"]["tools"],
        json!({"listChanged": false})
    );
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "descant");
    // How mail arrives and is answered, for every agent's instructions (AC-020).
    assert_eq!(
        answers[0]["result"]["instructions"],
        descant_protocol::tools::INSTRUCTIONS
    );
    assert_eq!(answers[1]["result"]["protocolVersion"], MCP_VERSIONS[0]);
    assert_eq!(answers[2], json!({"jsonrpc": "2.0", "id": 3, "result": {}}));
}

/// The tools as `protocol` defines them, the same for every agent (AC-005).
#[test]
fn the_tools_are_listed_from_protocol() {
    let mut daemon = StandIn::default();
    let answers = session(&mut daemon, &[request(1, "tools/list", json!({}))]);
    let listed = answers[0]["result"]["tools"].as_array().unwrap();
    let expected: Vec<Value> = Tool::WORKER
        .iter()
        .map(|t| json!({"name": t.name(), "description": t.description(), "inputSchema": t.input_schema()}))
        .collect();
    assert_eq!(listed, &expected);
}

#[test]
fn a_call_answers_with_the_daemons_result_as_text() {
    let mut daemon = StandIn {
        answer: Some(Ok(json!({"mail": 7, "repeated": false}))),
        ..StandIn::default()
    };
    let arguments = json!({"to": "lead", "body": "done", "client_id": "c1"});
    let answers = session(
        &mut daemon,
        &[request(
            4,
            "tools/call",
            json!({"name": "send", "arguments": arguments}),
        )],
    );
    assert_eq!(daemon.asked, [(Tool::Send, arguments)]);
    let result = &answers[0]["result"];
    assert_eq!(result["isError"], false);
    assert_eq!(result["content"][0]["type"], "text");
    let text: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, json!({"mail": 7, "repeated": false}));
}

#[test]
fn a_refusal_is_a_tool_error_with_the_clis_code() {
    let mut daemon = StandIn {
        answer: Some(Err(ToolError {
            refusal: Some(Refusal::RouteNotAllowed),
            message: "the score does not let role `peer` message role `chair`".into(),
        })),
        ..StandIn::default()
    };
    let answers = session(
        &mut daemon,
        &[request(5, "tools/call", json!({"name": "team"}))],
    );
    assert_eq!(daemon.asked, [(Tool::Team, Value::Null)]);
    let result = &answers[0]["result"];
    assert_eq!(result["isError"], true);
    let text: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text["refusal"], "route_not_allowed");
}

#[test]
fn a_client_refusal_keeps_its_code_and_other_failures_have_none() {
    let refused = ClientError::Refused {
        refusal: Refusal::DaemonUnreachable,
        message: "the Descant daemon is not running".into(),
    };
    assert_eq!(
        tool_error(&refused),
        ToolError {
            refusal: Some(Refusal::DaemonUnreachable),
            message: "the Descant daemon is not running".into(),
        }
    );
    let fault = ClientError::Fault {
        code: -32603,
        message: "boom".into(),
    };
    assert_eq!(tool_error(&fault).refusal, None);
}

#[test]
fn what_is_not_a_call_of_this_server_is_a_json_rpc_error() {
    let mut daemon = StandIn::default();
    let input = format!(
        "not json\n{}\n{}\n{}\n",
        request(1, "resources/list", json!({})),
        request(2, "tools/call", json!({"name": "stop", "arguments": {}})),
        json!({"jsonrpc": "2.0", "id": 9, "result": {}}),
    );
    let mut output = Vec::new();
    serve(input.as_bytes(), &mut output, &mut daemon).unwrap();
    let answers: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let codes: Vec<(Value, Value)> = answers
        .iter()
        .map(|a| (a["id"].clone(), a["error"]["code"].clone()))
        .collect();
    assert_eq!(
        codes,
        [
            (Value::Null, json!(-32700)),
            (json!(1), json!(-32601)),
            (json!(2), json!(-32602)),
        ],
        "a response sent to the server is not answered"
    );
    assert_eq!(daemon.asked, []);
}
