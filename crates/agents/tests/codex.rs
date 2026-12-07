//! The Codex mapping against messages recorded from the real agent (Codex 0.163.0, model
//! `gpt-6-luna` at low effort, Linux, with the worker's launch arguments) and against forged
//! messages.
//!
//! The recordings are in `tests/transcripts/codex/`, one message as the worker wrote it per
//! line; `record.py` records them again. Answers are cut to the fields Descant reads, and paths
//! and machine names are replaced, so that nothing of the recording machine is kept.

use descant_agents::codex::{self, Event, NotReady, Session, Started};
use descant_agents::{Delivery, DescantTools, Standing};
use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, TurnId};
use descant_domain::mail::Body;
use descant_domain::score::{Permissions, RoleName};
use descant_domain::turn::{AbandonCause, OpenTurn, Outcome, Settlement, UnfinishedReason};
use serde_json::{Value, json};

/// The paths the recordings were made with, as `record.py` replaced them.
const TOOLS: DescantTools<'static> = DescantTools {
    program: "/work/bin/descant",
    credential_file: "/work/state/workers/7.credential",
    state_dir: "/work/state",
};

/// How the daemon's per-worker task would settle what the worker reported.
#[derive(Debug, PartialEq, Eq)]
enum Settled {
    Completed,
    Unfinished(UnfinishedReason),
    /// An end with no turn open, or naming another: it settles nothing.
    Stray,
    /// `turn/start` bound nothing: the turn ends unfinished and the worker is stopped.
    NotBound,
}

const INTERRUPTED: Settled = Settled::Unfinished(UnfinishedReason::Reported(Outcome::Interrupted));
const FAILED: Settled = Settled::Unfinished(UnfinishedReason::Reported(Outcome::Failed));

fn transcript(name: &str) -> String {
    let path = format!(
        "{}/tests/transcripts/codex/{name}.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn session(permissions: Permissions) -> Session {
    Session::new("/work/repo", Some("gpt-6-luna"), permissions).0
}

fn body() -> Body {
    Body::new("hello")
}

/// One mail, as a batch.
fn deliver(session: &mut Session) -> Result<String, NotReady> {
    let role = RoleName::new("lead").unwrap();
    let body = body();
    let mail = Delivery {
        mail: MailId::new(1),
        from: ParticipantId::new(1),
        from_role: &role,
        redelivered: false,
        body: &body,
    };
    session.deliver(&[mail])
}

/// What one replay saw besides the settlements.
#[derive(Debug, Default)]
struct Replay {
    settled: Vec<Settled>,
    started: Vec<Started>,
    refused: Vec<String>,
    replies: Vec<Value>,
    written: Vec<Value>,
    others: usize,
}

/// Gives the session its next batch, if `batches` are not all given yet.
fn give(session: &mut Session, seen: &mut Replay, given: &mut u64, batches: u64) {
    if *given < batches {
        *given += 1;
        let line = deliver(session).unwrap();
        seen.written.push(serde_json::from_str(&line).unwrap());
    }
}

/// Replays `messages` as the per-worker task does: once the session has started, `batches`
/// batches are given to it, each once the turn before it has ended; each is bound to the turn
/// id its answer gives, and each reported end is given to the open turn. A turn still open
/// when the messages end belongs to a process that exited.
fn replay(messages: &str, permissions: Permissions, batches: u64) -> Replay {
    let worker = ParticipantId::new(7);
    let mut session = session(permissions);
    let mut seen = Replay::default();
    let mut given = 0;
    let mut open: Option<OpenTurn> = None;
    for line in messages.lines() {
        let read = session.read(line);
        seen.replies.extend(
            read.replies
                .iter()
                .map(|r| serde_json::from_str(r).unwrap()),
        );
        for event in read.events {
            match event {
                Event::Started(started) => {
                    seen.started.push(started);
                    give(&mut session, &mut seen, &mut given, batches);
                }
                Event::Bound(id) => {
                    open = Some(OpenTurn::restore(TurnId::new(given), worker, Some(id)));
                }
                Event::NotBound(_) => seen.settled.push(Settled::NotBound),
                Event::TurnEnded(end) => {
                    let Some(turn) = open.take() else {
                        seen.settled.push(Settled::Stray);
                        continue;
                    };
                    match turn.settle(&end) {
                        Settlement::Completed(_) => seen.settled.push(Settled::Completed),
                        Settlement::Unfinished(turn) => {
                            seen.settled.push(Settled::Unfinished(turn.reason()));
                        }
                        Settlement::Stray(turn) => {
                            seen.settled.push(Settled::Stray);
                            open = Some(turn);
                            continue;
                        }
                    }
                    give(&mut session, &mut seen, &mut given, batches);
                }
                Event::Refused { request } => seen.refused.push(request),
                Event::NotStarted(why) => panic!("not started: {why}"),
                Event::SubAgentUsed | Event::Unreadable => panic!("unexpected {event:?}"),
                Event::Other => seen.others += 1,
            }
        }
    }
    if let Some(turn) = open {
        let reason = turn.abandon(AbandonCause::ProcessExited).reason();
        seen.settled.push(Settled::Unfinished(reason));
    }
    seen
}

#[test]
fn a_completed_turn_settles_its_batch_as_completed() {
    let seen = replay(&transcript("completed"), Permissions::Refuse, 1);
    assert_eq!(seen.settled, [Settled::Completed]);
    // The batch is given with `turn/start`, as the recording's fifth request.
    let written = &seen.written[0];
    assert_eq!(written["id"], 5);
    assert_eq!(written["method"], "turn/start");
    let text = written["params"]["input"][0]["text"].as_str().unwrap();
    assert!(text.contains("\"text\": \"hello\""), "{text}");
    assert_eq!(seen.started.len(), 1);
    assert_eq!(
        codex::refusals(&seen.started[0], &TOOLS),
        Vec::<String>::new()
    );
}

/// The recorded completion, forged to `failed`: the batch is given again.
#[test]
fn a_failed_turn_gives_its_batch_again() {
    let forged = transcript("completed").replace(
        "\"status\":\"completed\",\"error\":null",
        "\"status\":\"failed\",\"error\":{\"message\":\"usage limit\"}",
    );
    assert_ne!(forged, transcript("completed"));
    let seen = replay(&forged, Permissions::Refuse, 1);
    assert_eq!(seen.settled, [FAILED]);
}

#[test]
fn two_turns_in_one_thread_each_settle_their_own_batch() {
    let seen = replay(&transcript("two-turns"), Permissions::Refuse, 2);
    assert_eq!(seen.settled, [Settled::Completed, Settled::Completed]);
    assert_eq!(seen.written[1]["id"], 6);
}

#[test]
fn an_interrupted_turn_gives_its_batch_again() {
    let seen = replay(&transcript("interrupted"), Permissions::Refuse, 1);
    assert_eq!(seen.settled, [INTERRUPTED]);
}

#[test]
fn a_process_that_ends_mid_turn_leaves_its_turn_unfinished() {
    let seen = replay(&transcript("process-ended"), Permissions::Refuse, 1);
    assert_eq!(
        seen.settled,
        [Settled::Unfinished(UnfinishedReason::Abandoned(
            AbandonCause::ProcessExited
        ))]
    );
}

/// A refusing role: the command's approval is declined, the refusal is reported with only its
/// kind, and the turn goes on to complete.
#[test]
fn a_declined_approval_is_answered_reported_and_the_turn_completes() {
    let seen = replay(&transcript("approval-declined"), Permissions::Refuse, 1);
    assert_eq!(seen.settled, [Settled::Completed]);
    assert_eq!(
        seen.refused,
        ["running a command (`item/commandExecution/requestApproval`)"]
    );
    let answer = seen
        .replies
        .iter()
        .find(|reply| {
            reply
                .get("result")
                .is_some_and(|r| r.get("decision").is_some())
        })
        .unwrap();
    assert_eq!(
        *answer,
        json!({"jsonrpc": "2.0", "id": 0, "result": {"decision": "decline"}})
    );
}

/// An allowing role is never asked: the command runs and the turn completes.
#[test]
fn an_allowed_command_runs_without_asking() {
    let seen = replay(&transcript("command-allow"), Permissions::Allow, 1);
    assert_eq!(seen.settled, [Settled::Completed]);
    assert_eq!(seen.refused, Vec::<String>::new());
}

/// `turn/start` answered with an error: nothing is bound, so the turn ends unfinished.
#[test]
fn a_turn_start_the_worker_refuses_binds_nothing() {
    let mut session = session(Permissions::Refuse);
    let mut events = Vec::new();
    for line in transcript("turn-start-refused").lines() {
        let read = session.read(line);
        if read.events.iter().any(|e| matches!(e, Event::Started(_))) {
            assert_eq!(
                serde_json::from_str::<Value>(&deliver(&mut session).unwrap()).unwrap()["id"],
                5
            );
        }
        events.extend(read.events);
    }
    let not_bound: Vec<&String> = events
        .iter()
        .filter_map(|e| match e {
            Event::NotBound(why) => Some(why),
            _ => None,
        })
        .collect();
    assert_eq!(not_bound.len(), 1, "{events:?}");
    assert!(not_bound[0].contains("invalid thread id"), "{not_bound:?}");
    // Nothing is open: the next batch may be given.
    assert!(deliver(&mut session).is_ok());
}

/// A server of the Human's, disabled at launch: listed by the worker, but disabled and with no
/// tools, so the worker may go on.
#[test]
fn a_server_of_the_humans_disabled_at_launch_lets_the_worker_go_on() {
    let seen = replay(&transcript("human-server-disabled"), Permissions::Refuse, 0);
    let started = &seen.started[0];
    assert!(
        started
            .configured_servers
            .contains(&("humans".to_owned(), false))
    );
    assert!(started.servers.iter().any(|s| s.name == "humans"));
    assert_eq!(codex::refusals(started, &TOOLS), Vec::<String>::new());
}

/// The session opens with `initialize`, then `initialized` and `thread/start` with the role's
/// permission behaviour, then the two checks, in the order `record.py` asks.
#[test]
fn the_session_asks_in_order_with_the_roles_permission_behaviour() {
    for (permissions, approval, sandbox) in [
        (Permissions::Refuse, "untrusted", "read-only"),
        (Permissions::Allow, "never", "danger-full-access"),
    ] {
        let (mut session, first) = Session::new("/work/repo", None, permissions);
        let first: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(first["id"], 1);
        assert_eq!(first["method"], "initialize");
        assert_eq!(first["params"]["clientInfo"]["name"], "descant");
        let mut written = Vec::new();
        for line in transcript("completed").lines().take(2) {
            written.extend(session.read(line).replies);
        }
        let written: Vec<Value> = written
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            written[0],
            json!({"jsonrpc": "2.0", "method": "initialized"})
        );
        assert_eq!(
            written[1],
            json!({"jsonrpc": "2.0", "id": 2, "method": "thread/start", "params": {
                "cwd": "/work/repo", "ephemeral": true,
                "approvalPolicy": approval, "sandbox": sandbox}})
        );
        assert_eq!(written[2]["id"], 3);
        assert_eq!(written[2]["method"], "config/read");
        assert_eq!(written[3]["id"], 4);
        assert_eq!(written[3]["method"], "mcpServerStatus/list");
        assert_eq!(written[3]["params"]["threadId"], session.thread().unwrap());
    }
    let (session, _) = Session::new("/work/repo", Some("gpt-6-luna"), Permissions::Refuse);
    drop(session);
}

/// A started session, as the `completed` recording starts it, to forge messages against.
fn started() -> (Session, String) {
    let mut session = session(Permissions::Refuse);
    for line in transcript("completed").lines() {
        let read = session.read(line);
        if read.events.iter().any(|e| matches!(e, Event::Started(_))) {
            break;
        }
    }
    let thread = session.thread().unwrap().to_owned();
    (session, thread)
}

fn answer_turn_start(session: &mut Session, id: &str) -> Vec<Event> {
    let line = json!({"id": 5, "result": {"turn": {"id": id, "status": "inProgress"}}});
    session.read(&line.to_string()).events
}

fn completed(thread: &str, turn: &Value) -> String {
    json!({"method": "turn/completed", "params": {"threadId": thread, "turn": turn}}).to_string()
}

fn ended(events: &[Event]) -> Vec<ReportedEndView> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::TurnEnded(end) => Some(ReportedEndView {
                turn: end.agent_turn.as_ref().map(|t| t.as_str().to_owned()),
                outcome: end.outcome,
            }),
            _ => None,
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
struct ReportedEndView {
    turn: Option<String>,
    outcome: Outcome,
}

fn view(turn: Option<&str>, outcome: Outcome) -> ReportedEndView {
    ReportedEndView {
        turn: turn.map(str::to_owned),
        outcome,
    }
}

/// Only `status: completed` with no error, naming its turn, completes; every other status, an
/// error, or no id does not.
#[test]
fn forged_ends_complete_only_as_completed_with_no_error() {
    let cases = [
        (
            json!({"id": "t", "status": "completed", "error": null}),
            view(Some("t"), Outcome::Completed),
        ),
        (
            json!({"id": "t", "status": "completed"}),
            view(Some("t"), Outcome::Completed),
        ),
        (
            json!({"id": "t", "status": "completed", "error": {"message": "x"}}),
            view(Some("t"), Outcome::Failed),
        ),
        (
            json!({"id": "t", "status": "interrupted"}),
            view(Some("t"), Outcome::Interrupted),
        ),
        (
            json!({"id": "t", "status": "failed", "error": {"message": "x"}}),
            view(Some("t"), Outcome::Failed),
        ),
        (
            json!({"id": "t", "status": "inProgress"}),
            view(Some("t"), Outcome::Failed),
        ),
        (
            json!({"id": "t", "status": "Completed"}),
            view(Some("t"), Outcome::Failed),
        ),
        (
            json!({"id": "t", "status": true}),
            view(Some("t"), Outcome::Failed),
        ),
        (json!({"id": "t"}), view(Some("t"), Outcome::Failed)),
        (json!({"status": "completed"}), view(None, Outcome::Failed)),
        (
            json!({"id": 7, "status": "completed"}),
            view(None, Outcome::Failed),
        ),
    ];
    for (turn, expected) in cases {
        let (mut session, thread) = started();
        deliver(&mut session).unwrap();
        answer_turn_start(&mut session, "t");
        let events = session.read(&completed(&thread, &turn)).events;
        assert_eq!(ended(&events), [expected], "{turn}");
    }
}

/// An end naming another turn settles nothing and leaves the turn open; the turn's own end then
/// settles it, and a duplicate of it afterwards is stray.
#[test]
fn an_end_of_another_turn_or_a_duplicate_settles_nothing() {
    let (mut session, thread) = started();
    deliver(&mut session).unwrap();
    let bound = answer_turn_start(&mut session, "mine");
    assert_eq!(bound, [Event::Bound(AgentTurnId::new("mine"))]);
    let mut open = Some(OpenTurn::restore(
        TurnId::new(1),
        ParticipantId::new(7),
        Some(AgentTurnId::new("mine")),
    ));
    let mut settled = Vec::new();
    for turn in ["other", "mine", "mine"] {
        let line = completed(&thread, &json!({"id": turn, "status": "completed"}));
        for event in session.read(&line).events {
            let Event::TurnEnded(end) = event else {
                continue;
            };
            match open.take().map(|t| t.settle(&end)) {
                None => settled.push(Settled::Stray),
                Some(Settlement::Completed(_)) => settled.push(Settled::Completed),
                Some(Settlement::Stray(t)) => {
                    settled.push(Settled::Stray);
                    open = Some(t);
                }
                Some(Settlement::Unfinished(t)) => settled.push(Settled::Unfinished(t.reason())),
            }
        }
        // The worker is given nothing while its turn is open.
        if open.is_some() {
            assert_eq!(deliver(&mut session), Err(NotReady::TurnOpen));
        }
    }
    assert_eq!(
        settled,
        [Settled::Stray, Settled::Completed, Settled::Stray]
    );
    assert!(deliver(&mut session).is_ok(), "the next batch may be given");
}

/// An end with no turn open is still reported, for the daemon to find stray.
#[test]
fn an_end_with_no_turn_open_is_reported_and_settles_nothing() {
    let (mut session, thread) = started();
    let events = session
        .read(&completed(
            &thread,
            &json!({"id": "t", "status": "completed"}),
        ))
        .events;
    assert_eq!(ended(&events), [view(Some("t"), Outcome::Completed)]);
    // The recorded end of a turn no batch was given to.
    let seen = replay(&transcript("completed"), Permissions::Refuse, 0);
    assert_eq!(seen.settled, [Settled::Stray]);
}

/// Only the session's own thread counts: an end of another thread, or of none, is not an end.
#[test]
fn an_end_of_another_thread_is_not_an_end() {
    let (mut session, _) = started();
    deliver(&mut session).unwrap();
    answer_turn_start(&mut session, "t");
    for thread in [json!("another"), Value::Null] {
        let line = json!({"method": "turn/completed",
                          "params": {"threadId": thread, "turn": {"id": "t", "status": "completed"}}});
        assert_eq!(session.read(&line.to_string()).events, [Event::Other]);
    }
    assert_eq!(deliver(&mut session), Err(NotReady::TurnOpen));
}

/// An end read before its `turn/start` answer is given out after the bind, so the turn it
/// names is bound when it is settled.
#[test]
fn an_end_read_before_its_bind_is_given_after_it() {
    let (mut session, thread) = started();
    deliver(&mut session).unwrap();
    let early = session.read(&completed(
        &thread,
        &json!({"id": "t", "status": "completed"}),
    ));
    assert_eq!(early.events, [Event::Other]);
    let events = answer_turn_start(&mut session, "t");
    assert_eq!(events[0], Event::Bound(AgentTurnId::new("t")));
    assert_eq!(ended(&events[1..]), [view(Some("t"), Outcome::Completed)]);
    assert!(deliver(&mut session).is_ok());
}

/// `turn/start` answered with an error or without a turn id binds nothing.
#[test]
fn a_turn_start_answer_without_a_turn_id_binds_nothing() {
    for answer in [
        json!({"id": 5, "error": {"code": -32600, "message": "no"}}),
        json!({"id": 5, "result": {"turn": {"status": "inProgress"}}}),
        json!({"id": 5, "result": {"turn": {"id": "", "status": "inProgress"}}}),
        json!({"id": 5, "result": {"turn": {"id": 9}}}),
        json!({"id": 5, "result": {}}),
        json!({"id": 5}),
    ] {
        let (mut session, _) = started();
        deliver(&mut session).unwrap();
        let events = session.read(&answer.to_string()).events;
        assert!(
            matches!(events[..], [Event::NotBound(_)]),
            "{answer}: {events:?}"
        );
        assert!(deliver(&mut session).is_ok(), "{answer}");
    }
}

#[test]
fn no_batch_is_given_before_the_session_has_started() {
    let mut session = session(Permissions::Refuse);
    assert_eq!(deliver(&mut session), Err(NotReady::Starting));
    // `initialize` and `thread/start` answered, the checks not yet.
    for line in transcript("completed").lines().take(3) {
        session.read(line);
    }
    assert_eq!(deliver(&mut session), Err(NotReady::Starting));
}

#[test]
fn a_session_that_cannot_start_says_why() {
    for (taken, answer) in [
        (
            0,
            json!({"id": 1, "error": {"code": 1, "message": "not logged in"}}),
        ),
        (
            1,
            json!({"id": 2, "error": {"code": 1, "message": "no model"}}),
        ),
        (1, json!({"id": 2, "result": {"thread": {}}})),
        (
            2,
            json!({"id": 3, "error": {"code": 1, "message": "bad config"}}),
        ),
    ] {
        let mut session = session(Permissions::Refuse);
        for line in transcript("completed").lines().take(taken) {
            session.read(line);
        }
        let events = session.read(&answer.to_string()).events;
        assert!(
            matches!(events[..], [Event::NotStarted(_)]),
            "{answer}: {events:?}"
        );
        assert_eq!(deliver(&mut session), Err(NotReady::Starting));
    }
}

#[test]
fn lines_that_are_not_one_json_object_are_unreadable() {
    let (mut session, _) = started();
    for line in [
        "",
        "not json",
        "[1, 2]",
        "\"text\"",
        "{\"id\": 5} {\"id\": 6}",
    ] {
        assert_eq!(session.read(line).events, [Event::Unreadable], "{line:?}");
    }
}

#[test]
fn a_sub_agent_item_is_reported() {
    let (mut session, thread) = started();
    for kind in ["collabAgentToolCall", "subAgentActivity"] {
        for method in ["item/started", "item/completed"] {
            let line = json!({"method": method,
                              "params": {"threadId": thread, "item": {"type": kind, "id": "i"}}});
            assert_eq!(
                session.read(&line.to_string()).events,
                [Event::SubAgentUsed]
            );
        }
    }
}

/// Every request of the worker's is refused: approvals declined, the rest answered with an
/// error, so the turn never waits for an answer that does not come.
#[test]
fn every_request_of_the_workers_is_refused() {
    let cases = [
        (
            "item/commandExecution/requestApproval",
            json!({"result": {"decision": "decline"}}),
        ),
        (
            "item/fileChange/requestApproval",
            json!({"result": {"decision": "decline"}}),
        ),
        (
            "execCommandApproval",
            json!({"result": {"decision": "denied"}}),
        ),
        (
            "applyPatchApproval",
            json!({"result": {"decision": "denied"}}),
        ),
        (
            "item/permissions/requestApproval",
            json!({"result": {"permissions": {}, "scope": "turn"}}),
        ),
        (
            "mcpServer/elicitation/request",
            json!({"result": {"action": "decline", "content": null}}),
        ),
        (
            "item/tool/requestUserInput",
            json!({"error": {"code": -32601}}),
        ),
        ("item/tool/call", json!({"error": {"code": -32601}})),
        (
            "account/chatgptAuthTokens/refresh",
            json!({"error": {"code": -32601}}),
        ),
        (
            "no/such/request\u{1b}[31m",
            json!({"error": {"code": -32601}}),
        ),
    ];
    for (method, expected) in cases {
        let (mut session, thread) = started();
        let line = json!({"method": method, "id": "r-1", "params": {"threadId": thread}});
        let read = session.read(&line.to_string());
        let [Event::Refused { request }] = &read.events[..] else {
            panic!("{method}: {:?}", read.events);
        };
        assert!(!request.contains('\u{1b}'), "{request}");
        let reply: Value = serde_json::from_str(&read.replies[0]).unwrap();
        assert_eq!(reply["id"], "r-1");
        match (expected.get("result"), expected.get("error")) {
            (Some(result), _) => assert_eq!(reply["result"], *result, "{method}"),
            (_, Some(error)) => assert_eq!(reply["error"]["code"], error["code"], "{method}"),
            _ => unreachable!(),
        }
    }
}

/// The checks at start: each required setting as launched, no other MCP server enabled or
/// listed with tools, and Descant's server as launched.
#[test]
fn a_worker_not_as_launched_is_refused_at_start() {
    let base = replay(&transcript("completed"), Permissions::Refuse, 0).started[0].clone();
    assert_eq!(codex::refusals(&base, &TOOLS), Vec::<String>::new());
    let wrong = |change: &dyn Fn(&mut Started)| {
        let mut started = base.clone();
        change(&mut started);
        codex::refusals(&started, &TOOLS)
    };
    let one = |change: &dyn Fn(&mut Started), says: &str| {
        let found = wrong(change);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains(says), "{found:?}");
    };
    one(
        &|s| s.settings[3].1 = Some(true),
        "`agents.enabled` is Some(true)",
    );
    one(
        &|s| s.settings[2].1 = None,
        "`features.multi_agent_v2` is None",
    );
    one(
        &|s| {
            s.settings.remove(0);
        },
        "`features.hooks` was not reported",
    );
    one(
        &|s| s.configured_servers.push(("humans".into(), true)),
        "`humans` is enabled",
    );
    one(
        &|s| {
            s.servers.push(codex::ServerStatus {
                name: "humans".into(),
                runtime_status: Some("connected".into()),
                tools: Vec::new(),
            });
        },
        "`humans` is connected",
    );
    one(
        &|s| {
            s.servers.push(codex::ServerStatus {
                name: "humans".into(),
                runtime_status: Some("disabled".into()),
                tools: vec!["x".into()],
            });
        },
        "with 1 tool",
    );
    one(&|s| s.descant_server = None, "`descant` is not the one");
    one(
        &|s| s.descant_server.as_mut().unwrap()["command"] = "/elsewhere/descant".into(),
        "`descant` is not the one",
    );
    one(
        &|s| s.descant_server.as_mut().unwrap()["url"] = "http://localhost:1".into(),
        "`descant` is not the one",
    );
    one(
        &|s| s.descant_server.as_mut().unwrap()["env"]["OTHER"] = "1".into(),
        "`descant` is not the one",
    );
}

#[test]
fn the_launch_disables_the_humans_servers_and_names_descants() {
    let launch = codex::launch(
        &TOOLS,
        &["github".into(), "my server".into(), "descant".into()],
    );
    assert_eq!(launch.program, "codex");
    let args = launch.args;
    assert_eq!(args[..3], ["app-server", "--disable", "hooks"]);
    let settings: Vec<&str> = args[3..]
        .chunks(2)
        .map(|pair| {
            assert_eq!(pair[0], "-c");
            pair[1].as_str()
        })
        .collect();
    assert_eq!(
        settings,
        [
            "features.apps=false",
            "agents.enabled=false",
            "features.multi_agent_v2=false",
            "mcp_servers.github.enabled=false",
            "mcp_servers.\"my server\".enabled=false",
            "mcp_servers.descant.enabled=true",
            "mcp_servers.descant.command=\"/work/bin/descant\"",
            "mcp_servers.descant.args=[\"mcp\",\"--credential-file\",\"/work/state/workers/7.credential\"]",
            "mcp_servers.descant.env={DESCANT_STATE_DIR = \"/work/state\"}",
            "mcp_servers.descant.default_tools_approval_mode=\"approve\"",
        ]
    );
}

/// A path with a quote, a backslash or a control character is still one TOML string.
#[test]
fn paths_are_given_as_toml_strings() {
    let tools = DescantTools {
        program: "/a \"b\"\\c\td",
        credential_file: "/x",
        state_dir: "/y",
    };
    let args = codex::launch(&tools, &[]).args;
    let command = args
        .iter()
        .find_map(|a| a.strip_prefix("mcp_servers.descant.command="))
        .unwrap();
    let parsed: toml_edit::Document<String> = format!("v = {command}").parse().unwrap();
    assert_eq!(parsed["v"].as_str(), Some(tools.program));
}

#[test]
fn the_humans_servers_are_read_from_a_config_toml() {
    let text = "model = \"x\"\n[mcp_servers.github]\ncommand = \"gh\"\n\
                [mcp_servers.\"my server\"]\nurl = \"http://x\"\n[mcp_servers.github.env]\nA = \"1\"\n";
    assert_eq!(
        codex::mcp_servers_in(text).unwrap(),
        ["github", "my server"]
    );
    assert_eq!(
        codex::mcp_servers_in("mcp_servers = { inline = { command = \"x\" } }").unwrap(),
        ["inline"]
    );
    assert_eq!(codex::mcp_servers_in("").unwrap(), Vec::<String>::new());
    assert!(codex::mcp_servers_in("[mcp_servers").is_err());
}

#[test]
fn the_version_is_read_and_stands_as_listed() {
    assert_eq!(
        codex::read_version("codex-cli 0.163.0\n").as_deref(),
        Some("0.163.0")
    );
    assert_eq!(
        codex::read_version("codex-cli 0.173.0-alpha.2").as_deref(),
        Some("0.173.0-alpha.2")
    );
    for printed in [
        "",
        "0.163.0",
        "codex 0.163.0",
        "codex-cli",
        "codex-cli latest",
    ] {
        assert_eq!(codex::read_version(printed), None, "{printed:?}");
    }
    assert_eq!(codex::standing("0.163.0", &[]), Standing::Tested);
    assert_eq!(codex::standing("0.173.0", &[]), Standing::Untested);
    assert_eq!(
        codex::standing("0.163.0", &[("0.163.0", "why")]),
        Standing::Breaking("why")
    );
}
