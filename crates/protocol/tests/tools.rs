//! The agent tools: their names and params as every agent is given them (AC-005), and the call
//! each makes.

use descant_protocol::tools::{By, FoundParams, Tool, ToolError};
use descant_protocol::{Call, Credential, ReadScore, Refusal, SessionAgent, SessionCaller};
use serde_json::{Value, json};

#[test]
fn a_workers_tools_are_team_send_start_and_retry_and_a_sessions_found_and_attend_besides() {
    let names = |set: &[Tool]| -> Vec<&str> { set.iter().map(|t| t.name()).collect() };
    assert_eq!(names(&Tool::WORKER), ["team", "send", "start", "retry"]);
    assert_eq!(
        names(&Tool::ATTENDED),
        ["team", "send", "start", "retry", "found", "attend"]
    );
    for tool in Tool::ATTENDED {
        assert_eq!(Tool::named(&Tool::ATTENDED, tool.name()), Some(tool));
    }
    for name in ["found", "attend", "stop"] {
        assert_eq!(Tool::named(&Tool::WORKER, name), None, "{name}");
    }
}

/// The params as an agent sees them: one object, nothing referred to outside it, and no
/// member beyond those named.
#[test]
fn each_tool_gives_its_params_whole() {
    let schema = |tool: Tool| tool.input_schema();
    for tool in Tool::ATTENDED {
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
    assert_eq!(
        properties(Tool::Send),
        ["body", "client_id", "kind", "reply_to", "to"]
    );
    let kinds = schema(Tool::Send).to_string();
    for kind in ["task", "handback", "rework", "ask", "note", "alert"] {
        assert!(kinds.contains(&format!("\"{kind}\"")), "{kind}: {kinds}");
    }
    assert_eq!(
        required(Tool::Send),
        [json!("to"), json!("body"), json!("client_id")]
    );
    assert_eq!(schema(Tool::Send)["properties"]["body"]["type"], "string");
    assert_eq!(properties(Tool::Start), ["role"]);
    assert_eq!(required(Tool::Start), [json!("role")]);
    assert_eq!(properties(Tool::Found), ["name", "score"]);
    assert_eq!(required(Tool::Found), [json!("score")]);
    assert_eq!(properties(Tool::Attend), ["team"]);
    assert_eq!(required(Tool::Attend), [json!("team")]);
}

#[test]
fn each_tool_makes_its_call_as_the_worker_with_no_team() {
    let by = By::Worker(Credential::new("ab"));
    let call = |tool: Tool, arguments: Value| tool.call(arguments, &by).unwrap();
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
    let by = By::Worker(Credential::new("ab"));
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
        (Tool::Attend, json!({})),
        (Tool::Attend, json!({"team": "t", "session": 1})),
    ] {
        let fault = tool.call(arguments.clone(), &by).unwrap_err();
        assert!(
            fault.starts_with(&format!("the arguments of `{}`", tool.name())),
            "{arguments}: {fault}"
        );
    }
}

/// A session's call carries the session, never a credential; `found` carries the score as its
/// caller read it, and the directory it is founded in. No tool takes a session's id.
#[test]
fn a_sessions_tools_make_their_calls_as_the_session() {
    let by = By::Session(SessionCaller {
        key: Credential::new("k"),
        agent: SessionAgent::Codex,
        session_id: Some("s1".into()),
        process: None,
        directory: "/work".into(),
        codex_home: None,
        codex_program: None,
    });
    let session = json!({"key": "k", "agent": "codex", "session_id": "s1", "directory": "/work"});
    let wire = |call: Call| serde_json::to_value(call).unwrap();
    assert_eq!(
        wire(Tool::Attend.call(json!({"team": "t"}), &by).unwrap()),
        json!({"method": "team.attend", "params": {"session": session, "team": "t"}})
    );
    assert_eq!(
        wire(Tool::Team.call(json!({}), &by).unwrap()),
        json!({"method": "team.describe", "params": {"session": session}})
    );
    let params = Tool::found_params(json!({"score": "lead-peer"})).unwrap();
    assert_eq!(
        params,
        FoundParams {
            score: "lead-peer".into(),
            name: None
        }
    );
    let read = ReadScore {
        name: "lead-peer".into(),
        text: "text".into(),
        prompts: std::collections::BTreeMap::new(),
    };
    let found = Tool::found(&by, params.clone(), read.clone(), "/p".into());
    assert_eq!(
        wire(found),
        json!({"method": "team.found", "params": {"session": session, "score": "lead-peer",
            "score_text": "text", "directory": "/p"}})
    );
    let with_prompts = ReadScore {
        prompts: [("lead.md".to_owned(), "Plan.".to_owned())].into(),
        ..read
    };
    let found = Tool::found(&by, params, with_prompts, "/p".into());
    assert_eq!(
        wire(found)["params"]["prompts"],
        json!({"lead.md": "Plan."})
    );
    assert!(Tool::found_params(json!({"score": "x", "session_id": "other"})).is_err());
    for tool in Tool::ATTENDED {
        let schema = tool.input_schema().to_string();
        assert!(!schema.contains("session"), "{}: {schema}", tool.name());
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
    let listed =
        |key: &str| -> Vec<String> { document[key].as_object().unwrap().keys().cloned().collect() };
    assert_eq!(listed("x-tools"), ["retry", "send", "start", "team"]);
    assert_eq!(
        listed("x-attended-tools"),
        ["attend", "found", "retry", "send", "start", "team"]
    );
    for tool in Tool::ATTENDED {
        let entry = &document["x-attended-tools"][tool.name()];
        assert_eq!(entry["method"], tool.method());
        assert_eq!(entry["description"], tool.description());
        assert!(
            document["x-results"].get(tool.method()).is_some(),
            "{}",
            tool.method()
        );
    }
}
