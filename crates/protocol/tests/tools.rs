//! The agent tools: their names and params as every agent is given them (AC-005), and the call
//! each makes.

use std::collections::BTreeMap;

use descant_domain::score::{Isolation, Limits, Right, Role, RoleName, Score};
use descant_protocol::tools::{By, FoundParams, Tool, ToolError};
use descant_protocol::{Call, Credential, ReadScore, Refusal, SessionAgent, SessionCaller};
use serde_json::{Value, json};

#[test]
fn a_workers_tools_are_team_send_start_retry_and_the_work_tools_and_a_sessions_found_and_attend_besides()
 {
    let names = |set: &[Tool]| -> Vec<&str> { set.iter().map(|t| t.name()).collect() };
    let worker = [
        "team",
        "send",
        "start",
        "retry",
        "create_assignment",
        "dispatch",
        "ask",
        "answer",
        "hand_back",
        "verify",
        "decide",
        "abandon",
        "reclaim",
        "assignments",
    ];
    assert_eq!(names(&Tool::WORKER), worker);
    assert_eq!(names(&Tool::BASE), worker[..4]);
    assert_eq!(
        names(&Tool::ATTENDED),
        [&worker[..], &["found", "attend"]].concat()
    );
    for tool in Tool::ATTENDED {
        assert_eq!(Tool::named(&Tool::ATTENDED, tool.name()), Some(tool));
    }
    for name in ["found", "attend", "stop"] {
        assert_eq!(Tool::named(&Tool::WORKER, name), None, "{name}");
    }
}

fn name(text: &str) -> RoleName {
    RoleName::new(text).unwrap()
}

/// A score of `roles`, each with its rights, founded by the first; every role messages and
/// starts every other.
fn score_of(roles: &[(&str, &[Right])]) -> Score {
    let all: Vec<RoleName> = roles.iter().map(|(r, _)| name(r)).collect();
    let declared: BTreeMap<RoleName, Role> = roles
        .iter()
        .map(|(role, work)| {
            let declared = Role {
                may_message: all.iter().cloned().collect(),
                may_start: all.iter().cloned().collect(),
                work: work.iter().copied().collect(),
                isolation: if work.contains(&Right::Write) {
                    Isolation::Worktree
                } else {
                    Isolation::None
                },
                max_instances: 4,
                ..Role::default()
            };
            (name(role), declared)
        })
        .collect();
    let work = roles.iter().any(|(_, work)| !work.is_empty());
    let limits = Limits {
        max_participants: 8,
        max_writers: work.then_some(3),
    };
    Score::new(all[0].clone(), limits, declared).unwrap()
}

/// AC-001 and AC-014 for the tools: a worker's set is chosen from its role. Under `slp`'s
/// rights the supervisor lists no work tool, the lead every one of the coordinator's, a peer
/// asking, handing back and the list; under `lead-reviewer`'s, the reviewer deciding and
/// abandoning besides; in a conversation-only score no role lists one.
#[test]
fn a_workers_tools_are_chosen_from_its_role() {
    let names = |set: Vec<Tool>| -> Vec<&str> { set.iter().map(|t| t.name()).collect() };
    let base = ["team", "send", "start", "retry"];
    let with = |work: &[&'static str]| [&base[..], work].concat();
    let slp = score_of(&[
        ("supervisor", &[]),
        (
            "lead",
            &[
                Right::Create,
                Right::Dispatch,
                Right::Answer,
                Right::Decide,
                Right::Verify,
            ],
        ),
        ("peer", &[Right::Write]),
    ]);
    assert_eq!(names(Tool::of_role(&slp, &name("supervisor"))), base);
    assert_eq!(
        names(Tool::of_role(&slp, &name("lead"))),
        with(&[
            "create_assignment",
            "dispatch",
            "ask",
            "answer",
            "hand_back",
            "verify",
            "decide",
            "abandon",
            "reclaim",
            "assignments"
        ])
    );
    let peer = with(&["ask", "hand_back", "assignments"]);
    assert_eq!(names(Tool::of_role(&slp, &name("peer"))), peer);
    let lead_reviewer = score_of(&[
        ("lead", &[Right::Create, Right::Dispatch, Right::Answer]),
        ("peer", &[Right::Write]),
        ("reviewer", &[Right::Verify, Right::Decide]),
    ]);
    assert_eq!(
        names(Tool::of_role(&lead_reviewer, &name("lead"))),
        with(&[
            "create_assignment",
            "dispatch",
            "ask",
            "answer",
            "hand_back",
            "abandon",
            "reclaim",
            "assignments"
        ])
    );
    assert_eq!(names(Tool::of_role(&lead_reviewer, &name("peer"))), peer);
    assert_eq!(
        names(Tool::of_role(&lead_reviewer, &name("reviewer"))),
        with(&[
            "ask",
            "hand_back",
            "verify",
            "decide",
            "abandon",
            "assignments"
        ])
    );
    let talk = score_of(&[("lead", &[]), ("peer", &[])]);
    for role in ["lead", "peer"] {
        assert_eq!(names(Tool::of_role(&talk, &name(role))), base);
    }
    // As `descant mcp --tools` and pi's `--tools` take the set.
    let set = Tool::of_role(&slp, &name("peer"));
    assert_eq!(
        Tool::list(&set),
        "team,send,start,retry,ask,hand_back,assignments"
    );
    assert_eq!(Tool::parse_list(&Tool::list(&set)), Ok(set));
    assert_eq!(Tool::parse_list(""), Ok(Vec::new()));
    for wrong in ["team,found", "team,team", "read"] {
        assert!(Tool::parse_list(wrong).is_err(), "{wrong}");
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
    assert_eq!(
        properties(Tool::CreateAssignment),
        ["base", "outcome", "scope", "writable"]
    );
    assert_eq!(
        required(Tool::CreateAssignment),
        [json!("outcome"), json!("base")]
    );
    assert_eq!(properties(Tool::Dispatch), ["assignment", "to"]);
    assert_eq!(required(Tool::Dispatch), [json!("assignment"), json!("to")]);
    assert_eq!(properties(Tool::Assignments), ["all", "assignment"]);
    assert_eq!(required(Tool::Assignments), Vec::<Value>::new());
    for tool in [Tool::Ask, Tool::Answer] {
        assert_eq!(properties(tool), ["assignment", "text"], "{}", tool.name());
        assert_eq!(required(tool), [json!("assignment"), json!("text")]);
    }
    // A read-only assignment is handed back with a text, a writable one with its commit.
    assert_eq!(properties(Tool::HandBack), ["assignment", "commit", "text"]);
    assert_eq!(required(Tool::HandBack), [json!("assignment")]);
    assert_eq!(
        properties(Tool::Decide),
        ["assignment", "candidate", "decision", "override", "reason"]
    );
    assert_eq!(
        required(Tool::Decide),
        [json!("assignment"), json!("decision")]
    );
    let decisions = schema(Tool::Decide).to_string();
    for decision in ["accept", "send_back", "abandon"] {
        assert!(
            decisions.contains(&format!("\"{decision}\"")),
            "{decisions}"
        );
    }
    assert_eq!(properties(Tool::Abandon), ["assignment", "reason"]);
    assert_eq!(
        required(Tool::Abandon),
        [json!("assignment"), json!("reason")]
    );
    assert_eq!(properties(Tool::Reclaim), ["assignment"]);
    assert_eq!(required(Tool::Reclaim), [json!("assignment")]);
}

/// A writable handback names its commit; an acceptance its candidate, and an override.
#[test]
fn a_handback_names_its_commit_and_an_acceptance_its_candidate() {
    let by = By::Worker(Credential::new("ab"));
    let call = |tool: Tool, arguments: Value| tool.call(arguments, &by).unwrap();
    let wire = |call: Call| serde_json::to_value(call).unwrap();
    assert_eq!(
        wire(call(
            Tool::HandBack,
            json!({"assignment": 3, "commit": "0123abc"})
        )),
        json!({"method": "hand_back", "params": {"credential": "ab", "assignment": 3,
               "commit": "0123abc"}})
    );
    assert_eq!(
        wire(call(
            Tool::Decide,
            json!({"assignment": 3, "decision": "accept", "candidate": 2, "override": true,
                   "reason": "The other writer agreed."})
        )),
        json!({"method": "decide", "params": {"credential": "ab", "assignment": 3,
               "decision": "accept", "candidate": 2, "override": true,
               "reason": "The other writer agreed."}})
    );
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
    assert_eq!(
        wire(call(
            Tool::CreateAssignment,
            json!({"outcome": "Find the bug.", "base": "HEAD"})
        )),
        json!({"method": "create_assignment",
               "params": {"credential": "ab", "outcome": "Find the bug.", "base": "HEAD"}})
    );
    assert_eq!(
        wire(call(
            Tool::CreateAssignment,
            json!({"outcome": "Fix it.", "base": "main", "writable": true, "scope": ["src"]})
        )),
        json!({"method": "create_assignment",
               "params": {"credential": "ab", "outcome": "Fix it.", "base": "main",
                          "writable": true, "scope": ["src"]}})
    );
    assert_eq!(
        wire(call(Tool::Dispatch, json!({"assignment": 3, "to": "peer"}))),
        json!({"method": "dispatch", "params": {"credential": "ab", "assignment": 3, "to": "peer"}})
    );
    for none in [Value::Null, json!({})] {
        assert_eq!(
            wire(call(Tool::Assignments, none)),
            json!({"method": "assignments", "params": {"credential": "ab"}})
        );
    }
    assert_eq!(
        wire(call(
            Tool::Assignments,
            json!({"assignment": 3, "all": true})
        )),
        json!({"method": "assignments", "params": {"credential": "ab", "assignment": 3, "all": true}})
    );
    assert_eq!(
        wire(call(Tool::Verify, json!({"assignment": 3}))),
        json!({"method": "verify", "params": {"credential": "ab", "assignment": 3}})
    );
    for (tool, method) in [
        (Tool::Ask, "ask"),
        (Tool::Answer, "answer"),
        (Tool::HandBack, "hand_back"),
    ] {
        assert_eq!(
            wire(call(tool, json!({"assignment": 3, "text": "Which file?"}))),
            json!({"method": method, "params": {"credential": "ab", "assignment": 3, "text": "Which file?"}})
        );
    }
    assert_eq!(
        wire(call(
            Tool::Decide,
            json!({"assignment": 3, "decision": "accept"})
        )),
        json!({"method": "decide", "params": {"credential": "ab", "assignment": 3, "decision": "accept"}})
    );
    assert_eq!(
        wire(call(
            Tool::Decide,
            json!({"assignment": 3, "decision": "send_back", "reason": "Name the line."})
        )),
        json!({"method": "decide", "params": {"credential": "ab", "assignment": 3,
               "decision": "send_back", "reason": "Name the line."}})
    );
    assert_eq!(
        wire(call(
            Tool::Abandon,
            json!({"assignment": 3, "reason": "Not needed."})
        )),
        json!({"method": "abandon", "params": {"credential": "ab", "assignment": 3, "reason": "Not needed."}})
    );
    assert_eq!(
        wire(call(Tool::Reclaim, json!({"assignment": 3}))),
        json!({"method": "reclaim", "params": {"credential": "ab", "assignment": 3}})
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
        (Tool::CreateAssignment, json!({"outcome": "x"})),
        (
            Tool::CreateAssignment,
            json!({"outcome": "x", "base": "HEAD", "team": "other"}),
        ),
        (Tool::Dispatch, json!({"assignment": 1})),
        (Tool::Dispatch, json!({"assignment": "one", "to": "peer"})),
        (Tool::Assignments, json!({"team": "other"})),
        (Tool::Ask, json!({"assignment": 1})),
        (
            Tool::Answer,
            json!({"assignment": 1, "text": "x", "team": "other"}),
        ),
        (Tool::HandBack, json!({"text": "x"})),
        (Tool::HandBack, json!({"assignment": 1, "commit": 7})),
        (
            Tool::Decide,
            json!({"assignment": 1, "decision": "accept", "candidate": -1}),
        ),
        (Tool::Decide, json!({"assignment": 1, "decision": "maybe"})),
        (Tool::Decide, json!({"assignment": 1})),
        (Tool::Abandon, json!({"assignment": 1})),
        (Tool::Reclaim, json!({"assignment": 1, "team": "other"})),
        (Tool::Reclaim, json!({})),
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
    let worker = [
        "abandon",
        "answer",
        "ask",
        "assignments",
        "create_assignment",
        "decide",
        "dispatch",
        "hand_back",
        "reclaim",
        "retry",
        "send",
        "start",
        "team",
        "verify",
    ];
    assert_eq!(listed("x-tools"), worker);
    let mut attended = [&worker[..], &["attend", "found"]].concat();
    attended.sort_unstable();
    assert_eq!(listed("x-attended-tools"), attended);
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
