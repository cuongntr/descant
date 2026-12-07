//! The agent tools: their names and params as every agent is given them (AC-005), and the call
//! each makes.

use descant_protocol::tools::{Tool, ToolError};
use descant_protocol::{Call, Credential, Refusal};
use serde_json::{Value, json};

#[test]
fn the_tools_are_team_send_and_start() {
    let names: Vec<&str> = Tool::ALL.iter().map(|t| t.name()).collect();
    assert_eq!(names, ["team", "send", "start"]);
    for tool in Tool::ALL {
        assert_eq!(Tool::named(tool.name()), Some(tool));
    }
    assert_eq!(Tool::named("stop"), None);
}

/// The params as an agent sees them: one object, nothing referred to outside it, and no
/// member beyond those named.
#[test]
fn each_tool_gives_its_params_whole() {
    let schema = |tool: Tool| tool.input_schema();
    for tool in Tool::ALL {
        let schema = schema(tool);
        assert_eq!(schema["type"], "object", "{}", tool.name());
        assert_eq!(schema["additionalProperties"], false, "{}", tool.name());
        assert!(
            !schema.to_string().contains("$ref"),
            "{}: {schema}",
            tool.name()
        );
    }
    let properties = |tool: Tool| -> Vec<String> {
        schema(tool)["properties"]
            .as_object()
            .map(|p| p.keys().cloned().collect())
            .unwrap_or_default()
    };
    let required = |tool: Tool| -> Vec<Value> {
        schema(tool)["required"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(properties(Tool::Team), Vec::<String>::new());
    assert_eq!(properties(Tool::Send), ["body", "client_id", "to"]);
    assert_eq!(
        required(Tool::Send),
        [json!("to"), json!("body"), json!("client_id")]
    );
    assert_eq!(schema(Tool::Send)["properties"]["body"]["type"], "string");
    assert_eq!(properties(Tool::Start), ["role"]);
    assert_eq!(required(Tool::Start), [json!("role")]);
}

#[test]
fn each_tool_makes_its_call_as_the_worker_with_no_team() {
    let credential = Credential::new("ab");
    let call = |tool: Tool, arguments: Value| tool.call(arguments, credential.clone()).unwrap();
    let wire = |call: Call| serde_json::to_value(call).unwrap();

    for none in [Value::Null, json!({})] {
        assert_eq!(
            wire(call(Tool::Team, none)),
            json!({"method": "team.describe", "params": {"credential": "ab"}})
        );
    }
    assert_eq!(
        wire(call(
            Tool::Send,
            json!({"to": "lead", "body": "done", "client_id": "c1"})
        )),
        json!({"method": "send", "params": {"credential": "ab", "to": "lead", "body": "done", "client_id": "c1"}})
    );
    assert_eq!(
        wire(call(Tool::Start, json!({"role": "peer"}))),
        json!({"method": "start", "params": {"credential": "ab", "role": "peer"}})
    );
}

/// A worker cannot name another team, nor pass anything the tool does not take.
#[test]
fn arguments_beyond_the_params_are_refused() {
    let credential = Credential::new("ab");
    for (tool, arguments) in [
        (Tool::Team, json!({"team": "other"})),
        (
            Tool::Send,
            json!({"to": "lead", "body": "x", "client_id": "c", "team": "other"}),
        ),
        (Tool::Send, json!({"to": "lead", "body": "x"})),
        (Tool::Send, json!({"to": 2, "body": "x", "client_id": "c"})),
        (Tool::Start, json!({"role": "peer", "participant": 3})),
        (Tool::Start, json!({})),
        (Tool::Start, json!("peer")),
    ] {
        let fault = tool
            .call(arguments.clone(), credential.clone())
            .unwrap_err();
        assert!(
            fault.starts_with(&format!("the arguments of `{}`", tool.name())),
            "{arguments}: {fault}"
        );
    }
}

#[test]
fn a_refused_tool_call_carries_the_code_the_cli_gets() {
    let error = ToolError {
        refusal: Some(Refusal::RouteNotAllowed),
        message: "m".into(),
    };
    assert_eq!(
        serde_json::to_value(&error).unwrap(),
        json!({"refusal": "route_not_allowed", "message": "m"})
    );
    let fault = ToolError {
        refusal: None,
        message: "m".into(),
    };
    assert_eq!(
        serde_json::to_value(&fault).unwrap(),
        json!({"message": "m"})
    );
}

#[test]
fn the_committed_schema_names_each_tool_and_its_method() {
    let document = descant_protocol::schema::document();
    for tool in Tool::ALL {
        let entry = &document["x-tools"][tool.name()];
        assert_eq!(entry["method"], tool.method());
        assert_eq!(entry["description"], tool.description());
        assert!(
            document["x-results"].get(tool.method()).is_some(),
            "{}",
            tool.method()
        );
    }
}
