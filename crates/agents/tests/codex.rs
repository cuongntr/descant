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
use descant_domain::mail::{Body, Label};
use descant_domain::score::{Permissions, RoleName};
use descant_domain::turn::{
    AbandonCause, Failure, FailureClass, OpenTurn, Outcome, Settlement, UnfinishedReason,
};
use serde_json::{Value, json};

/// The paths the recordings were made with, as `record.py` replaced them.
const TOOLS: DescantTools<'static> = DescantTools {
    program: "/work/bin/descant",
    credential_file: "/work/state/workers/7.credential",
    state_dir: "/work/state",
    tools: "team,send,start,retry",
};

/// The server's arguments as the recordings made before a worker's tools were chosen from its
/// role (FEAT-004/WP-007) hold them, and as [`TOOLS`] launches them.
const RECORDED_ARGS: &str =
    r#""args":["mcp","--credential-file","/work/state/workers/7.credential"]"#;
const LAUNCHED_ARGS: &str = r#""args":["mcp","--credential-file","/work/state/workers/7.credential","--tools","team,send,start,retry"]"#;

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
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{path}: {e}"))
        .replace(RECORDED_ARGS, LAUNCHED_ARGS)
}

fn session(permissions: Permissions) -> Session {
    Session::new("/work/repo", Some("gpt-6-luna"), permissions, None).0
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
        label: Label::default(),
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
    /// Each reported end's failure, in order.
    failures: Vec<Option<Failure>>,
    /// The words of each in-turn wait on the provider.
    waiting: Vec<String>,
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
                Event::NotBound(_, failure) => {
                    seen.failures.push(failure);
                    seen.settled.push(Settled::NotBound);
                }
                Event::ProviderWaiting(words) => seen.waiting.push(words.as_str().to_owned()),
                Event::TurnEnded(end) => {
                    seen.failures.push(end.failure.clone());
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

/// The recorded completion, forged to `failed`: the turn ends unfinished, and the next batch,
/// the same mail given again among it, may be given.
#[test]
fn a_failed_turn_ends_unfinished_and_the_next_batch_may_be_given() {
    let forged = transcript("completed").replace(
        "\"status\":\"completed\",\"error\":null",
        "\"status\":\"failed\",\"error\":{\"message\":\"usage limit\"}",
    );
    assert_ne!(forged, transcript("completed"));
    let seen = replay(&forged, Permissions::Refuse, 2);
    assert_eq!(seen.settled, [FAILED]);
    assert_eq!(seen.written.len(), 2);
    // An error with no `codexErrorInfo`, a usage limit here, is not the provider's.
    let failure = seen.failures[0].clone().unwrap();
    assert_eq!(failure.class, FailureClass::Other);
    assert_eq!(failure.text.as_str(), "usage limit");
}

/// FEAT-004/WP-021 on WP-001's recordings: the provider at capacity fails the turn, which is
/// the provider's, in Codex's words; Codex's wait for it inside a turn is reported once per
/// `error` it sends, and the turn then completes.
#[test]
fn a_turn_the_provider_failed_is_the_providers_and_its_wait_is_reported() {
    let seen = replay(&transcript("provider-overloaded"), Permissions::Refuse, 1);
    assert_eq!(
        seen.settled,
        [Settled::Unfinished(UnfinishedReason::ProviderFailed)]
    );
    let failure = seen.failures[0].clone().unwrap();
    assert_eq!(failure.class, FailureClass::Provider);
    assert!(
        failure.text.as_str().contains("at capacity"),
        "{:?}",
        failure.text.as_str()
    );
    assert_eq!(seen.waiting, Vec::<String>::new());
    // Its `Debug` keeps the agent's words out of any log.
    assert!(!format!("{failure:?}").contains("capacity"));

    let seen = replay(&transcript("provider-waiting"), Permissions::Refuse, 1);
    assert_eq!(seen.settled, [Settled::Completed]);
    assert_eq!(seen.failures, [None]);
    assert_eq!(seen.waiting.len(), 1, "{:?}", seen.waiting);
    assert!(
        seen.waiting[0].contains("Reconnecting... 2/5"),
        "{:?}",
        seen.waiting
    );
    assert!(
        seen.waiting[0].contains("at capacity"),
        "{:?}",
        seen.waiting
    );
}

#[test]
fn two_turns_in_one_thread_each_settle_their_own_batch() {
    let seen = replay(&transcript("two-turns"), Permissions::Refuse, 2);
    assert_eq!(seen.settled, [Settled::Completed, Settled::Completed]);
    assert_eq!(seen.written[1]["id"], 6);
}

#[test]
fn an_interrupted_turn_ends_unfinished_and_the_next_batch_may_be_given() {
    let seen = replay(&transcript("interrupted"), Permissions::Refuse, 2);
    assert_eq!(seen.settled, [INTERRUPTED]);
    assert_eq!(seen.written.len(), 2);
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
    let recorded = transcript("command-allow");
    let seen = replay(&recorded, Permissions::Allow, 1);
    assert_eq!(seen.settled, [Settled::Completed]);
    assert_eq!(seen.refused, Vec::<String>::new());
    let ran = recorded.lines().any(|line| {
        let message: Value = serde_json::from_str(line).unwrap();
        let item = &message["params"]["item"];
        message["method"] == "item/completed"
            && item["type"] == "commandExecution"
            && item["status"] == "completed"
            && item["exitCode"] == 0
    });
    assert!(ran, "the command ran");
    assert!(!recorded.contains("requestApproval"));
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
            Event::NotBound(why, failure) => {
                // Codex's answer names no class: a refused start of its own, not its provider's.
                assert_eq!(failure.as_ref().map(|f| f.class), Some(FailureClass::Other));
                Some(why)
            }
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
        let (mut session, first) = Session::new("/work/repo", None, permissions, None);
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
    // The Human's model for the role goes with the thread.
    let mut session = session(Permissions::Refuse);
    let line = transcript("completed").lines().next().unwrap().to_owned();
    let thread_start: Value = serde_json::from_str(&session.read(&line).replies[1]).unwrap();
    assert_eq!(thread_start["params"]["model"], "gpt-6-luna");
}

/// The `thread/start` a session writes once `initialize` is answered, and the session.
fn thread_start(mut session: Session) -> (Session, Value) {
    let line = transcript("completed").lines().next().unwrap().to_owned();
    let replies = session.read(&line).replies;
    let thread_start = serde_json::from_str(&replies[1]).unwrap();
    (session, thread_start)
}

/// The sandbox a writer refusing prompts runs in, as `thread/start`'s answer reports it.
fn writers_sandbox(git_dir: &str) -> Value {
    json!({"type": "workspaceWrite", "writableRoots": [git_dir], "networkAccess": false,
        "excludeSlashTmp": true, "excludeTmpdirEnvVar": true})
}

const TREE: &str = "/state/copies/1/2/tree";
const GIT_DIR: &str = "/state/copies/1/2/git";

/// FEAT-004/WP-013, a Codex writer's launch: refusing prompts, its thread runs in its copy's
/// working tree in the `workspace-write` sandbox with the copy's Git directory as its one
/// writable root, `/tmp` and `$TMPDIR` not writable, no network, and approval `never`; each
/// setting named, so the Human's configuration widens none. Nothing else differs from a
/// reader's thread, and the process's arguments are a reader's. A writer allowing every
/// prompt is opened as any worker is.
#[test]
fn a_codex_writer_runs_in_workspace_write_with_its_copys_git_directory_as_its_one_root() {
    let card = Some("the card");
    let (_, writer) = thread_start(
        Session::new_writer(TREE, GIT_DIR, Some("gpt-6-luna"), Permissions::Refuse, card).0,
    );
    assert_eq!(
        writer,
        json!({"jsonrpc": "2.0", "id": 2, "method": "thread/start", "params": {
        "cwd": TREE, "ephemeral": true, "model": "gpt-6-luna",
        "developerInstructions": "the card",
        "approvalPolicy": "never", "sandbox": "workspace-write",
        "config": {"sandbox_workspace_write": {
            "writable_roots": [GIT_DIR],
            "network_access": false,
            "exclude_slash_tmp": true,
            "exclude_tmpdir_env_var": true,
        }}}})
    );
    // A reader's thread in the same directory differs only in its sandbox and approval.
    let (_, reader) =
        thread_start(Session::new(TREE, Some("gpt-6-luna"), Permissions::Refuse, card).0);
    let mut narrowed = writer.clone();
    let params = narrowed["params"].as_object_mut().unwrap();
    params.remove("config");
    params.insert("approvalPolicy".into(), "untrusted".into());
    params.insert("sandbox".into(), "read-only".into());
    assert_eq!(narrowed, reader);
    // Allowing every prompt: as any worker, with no writable root named.
    let (_, allowed) = thread_start(
        Session::new_writer(TREE, GIT_DIR, Some("gpt-6-luna"), Permissions::Allow, card).0,
    );
    let (_, worker) =
        thread_start(Session::new(TREE, Some("gpt-6-luna"), Permissions::Allow, card).0);
    assert_eq!(allowed, worker);
}

/// A writer's thread starts only when `thread/start`'s answer reports the sandbox it asked
/// for, exactly: a wider one, as the Human's configuration could make, or none, and the
/// session does not start.
#[test]
fn a_codex_writer_starts_only_in_the_sandbox_it_asked_for() {
    let answer = |sandbox: Option<Value>| {
        let mut result = json!({"thread": {"id": "t1"}, "model": "gpt-6-luna"});
        if let Some(sandbox) = sandbox {
            result["sandbox"] = sandbox;
        }
        json!({"id": 2, "result": result}).to_string()
    };
    let open = || {
        let (session, _) =
            thread_start(Session::new_writer(TREE, GIT_DIR, None, Permissions::Refuse, None).0);
        session
    };
    let mut writer = open();
    let read = writer.read(&answer(Some(writers_sandbox(GIT_DIR))));
    assert_eq!(writer.thread(), Some("t1"));
    assert_eq!(read.replies.len(), 2, "the two checks are asked");
    let mut wider = Vec::new();
    for (key, value) in [
        ("networkAccess", json!(true)),
        ("excludeSlashTmp", json!(false)),
        ("excludeTmpdirEnvVar", json!(false)),
        ("writableRoots", json!([GIT_DIR, "/home"])),
        ("writableRoots", json!(["/state/copies/1"])),
    ] {
        let mut sandbox = writers_sandbox(GIT_DIR);
        sandbox[key] = value;
        wider.push(Some(sandbox));
    }
    wider.push(Some(json!({"type": "dangerFullAccess"})));
    wider.push(None);
    for sandbox in wider {
        let mut writer = open();
        let read = writer.read(&answer(sandbox.clone()));
        assert!(
            matches!(&read.events[..], [Event::NotStarted(why)] if why.contains("sandbox")),
            "{sandbox:?}: {:?}",
            read.events
        );
        assert_eq!(read.replies, Vec::<String>::new());
        assert_eq!(writer.can_deliver(), Err(NotReady::Starting));
    }
    // A reader's thread is not held to a sandbox in the answer, as before.
    let (mut reader, _) = thread_start(session(Permissions::Refuse));
    let read = reader.read(&answer(None));
    assert_eq!(read.replies.len(), 2);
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
        // An end of the thread that names no turn ends the open one, never as completed.
        (
            json!({"status": "completed"}),
            view(Some("t"), Outcome::Failed),
        ),
        (
            json!({"id": 7, "status": "completed"}),
            view(Some("t"), Outcome::Failed),
        ),
        (
            json!({"id": "", "status": "completed"}),
            view(Some("t"), Outcome::Failed),
        ),
    ];
    for (turn, expected) in cases {
        let (mut session, thread) = started();
        deliver(&mut session).unwrap();
        answer_turn_start(&mut session, "t");
        let events = session.read(&completed(&thread, &turn)).events;
        assert_eq!(ended(&events), [expected], "{turn}");
        // Each of them ends the turn: the next batch may be given.
        assert!(deliver(&mut session).is_ok(), "{turn}");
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
    // One that names no turn, with none open, names none.
    let events = session
        .read(&completed(&thread, &json!({"status": "completed"})))
        .events;
    assert_eq!(ended(&events), [view(None, Outcome::Failed)]);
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

/// Several ends read before the bind are each given out after it, in order: the turn's own
/// end is not lost behind a duplicate or another turn's.
#[test]
fn every_end_read_before_the_bind_is_given_after_it_in_order() {
    for order in [["t", "other"], ["other", "t"], ["t", "t"]] {
        let (mut session, thread) = started();
        deliver(&mut session).unwrap();
        for id in order {
            let early = completed(&thread, &json!({"id": id, "status": "completed"}));
            assert_eq!(session.read(&early).events, [Event::Other]);
        }
        let events = answer_turn_start(&mut session, "t");
        assert_eq!(
            ended(&events[1..]),
            order.map(|id| view(Some(id), Outcome::Completed)),
            "{order:?}"
        );
        assert!(deliver(&mut session).is_ok(), "{order:?}");
    }
}

/// A turn id an earlier turn had binds nothing, so that a late end of the earlier turn cannot
/// settle the new one.
#[test]
fn a_turn_id_given_twice_binds_nothing_the_second_time() {
    let (mut session, thread) = started();
    deliver(&mut session).unwrap();
    answer_turn_start(&mut session, "t");
    session.read(&completed(
        &thread,
        &json!({"id": "t", "status": "completed"}),
    ));
    deliver(&mut session).unwrap();
    let again = json!({"id": 6, "result": {"turn": {"id": "t", "status": "inProgress"}}});
    let events = session.read(&again.to_string()).events;
    assert!(
        matches!(&events[..], [Event::NotBound(why, _)] if why.contains("earlier turn")),
        "{events:?}"
    );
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
            matches!(events[..], [Event::NotBound(_, _)]),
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

/// A check that fails ends the start for good: the other check answered afterwards does not
/// start the session.
#[test]
fn a_failed_check_is_not_undone_by_the_other() {
    let recorded = transcript("completed");
    let lines: Vec<&str> = recorded.lines().collect();
    let mut session = session(Permissions::Refuse);
    let mut events = Vec::new();
    for line in &lines[..3] {
        events.extend(session.read(line).events);
    }
    let failed = json!({"id": 4, "error": {"code": 1, "message": "no list"}});
    events.extend(session.read(&failed.to_string()).events);
    for line in &lines[3..] {
        let message: Value = serde_json::from_str(line).unwrap();
        if message["id"] != 4 {
            events.extend(session.read(line).events);
        }
    }
    assert!(
        events.iter().any(|e| matches!(e, Event::NotStarted(_))),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|e| matches!(e, Event::Started(_))),
        "{events:?}"
    );
    assert_eq!(deliver(&mut session), Err(NotReady::Starting));
}

/// A server list that is not as Codex gives it cannot be checked, so the worker is refused.
#[test]
fn a_server_list_that_cannot_be_read_is_refused() {
    let descant = json!({"name": "descant", "runtimeStatus": "connected", "tools": ["send"]});
    for (answer, says) in [
        (json!({}), "gave no list"),
        (json!({"data": "none"}), "gave no list"),
        (
            json!({"data": [descant], "nextCursor": "2"}),
            "only part of the list",
        ),
        (
            json!({"data": [descant, {"name": "x", "runtimeStatus": "disabled"}]}),
            "without a name or tools",
        ),
        (
            json!({"data": [descant, {"runtimeStatus": "disabled", "tools": []}]}),
            "without a name or tools",
        ),
        (
            json!({"data": [descant, {"name": "x", "runtimeStatus": "disabled", "tools": 3}]}),
            "without a name or tools",
        ),
    ] {
        let mut session = session(Permissions::Refuse);
        let mut started = None;
        for line in transcript("completed").lines() {
            let message: Value = serde_json::from_str(line).unwrap();
            let line = if message["id"] == 4 {
                json!({"id": 4, "result": answer}).to_string()
            } else {
                line.to_owned()
            };
            for event in session.read(&line).events {
                if let Event::Started(s) = event {
                    started = Some(s);
                }
            }
        }
        let found = codex::refusals(&started.unwrap(), &TOOLS);
        assert!(
            found.iter().any(|w| w.contains(says)),
            "{answer}: {found:?}"
        );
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

/// Asserts that `change`, made to what the `completed` recording reported at start, gives one
/// refusal, which says `says`.
fn refused_once(change: &dyn Fn(&mut Started), says: &str) {
    let mut started = replay(&transcript("completed"), Permissions::Refuse, 0).started[0].clone();
    assert_eq!(codex::refusals(&started, &TOOLS), Vec::<String>::new());
    change(&mut started);
    let found = codex::refusals(&started, &TOOLS);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains(says), "{found:?}");
}

/// Descant's own server must be there, running, and exactly as launched.
#[test]
fn descants_server_not_as_launched_is_refused_at_start() {
    let one = refused_once;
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
    one(
        &|s| s.descant_server.as_mut().unwrap()["enabled_tools"] = json!(["send"]),
        "`descant` is not the one",
    );
    one(
        &|s| s.descant_server.as_mut().unwrap()["default_tools_approval_mode"] = "prompt".into(),
        "`descant` is not the one",
    );
    for field in [
        "command",
        "args",
        "env",
        "enabled",
        "default_tools_approval_mode",
    ] {
        one(
            &|s| {
                s.descant_server
                    .as_mut()
                    .unwrap()
                    .as_object_mut()
                    .unwrap()
                    .remove(field);
            },
            "`descant` is not the one",
        );
    }
    one(
        &|s| s.servers.retain(|server| server.name != "descant"),
        "`descant` is not listed",
    );
    one(
        &|s| {
            for server in &mut s.servers {
                server.runtime_status = Some("failed".into());
            }
        },
        "`descant` is failed",
    );
}

/// The checks at start: each required setting as launched, no other MCP server enabled or
/// listed with tools, and Descant's server as launched.
#[test]
fn a_worker_not_as_launched_is_refused_at_start() {
    let one = refused_once;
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
}

/// What `health` reports of a Codex worker's sub-agents: each sub-agent setting not reported
/// off, and nothing for the other settings.
#[test]
fn the_sub_agent_settings_not_off_are_named() {
    let started = replay(&transcript("completed"), Permissions::Refuse, 0).started[0].clone();
    assert_eq!(codex::sub_agents_open(&started), Vec::<String>::new());
    let mut on = started.clone();
    on.settings[3].1 = Some(true);
    assert_eq!(codex::sub_agents_open(&on), ["agents.enabled"]);
    let mut missing = started.clone();
    missing
        .settings
        .retain(|(name, _)| name != "features.multi_agent_v2");
    assert_eq!(
        codex::sub_agents_open(&missing),
        ["features.multi_agent_v2"]
    );
    let mut hooks = started;
    hooks.settings[0].1 = Some(true);
    assert_eq!(codex::sub_agents_open(&hooks), Vec::<String>::new());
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
            "mcp_servers.descant.args=[\"mcp\", \"--credential-file\", \"/work/state/workers/7.credential\", \"--tools\", \"team,send,start,retry\"]",
            "mcp_servers.descant.env={DESCANT_STATE_DIR = \"/work/state\"}",
            "mcp_servers.descant.default_tools_approval_mode=\"approve\"",
        ]
    );
}

/// A path or a server name with a quote, a backslash or any control character, DEL included,
/// is still one TOML string, read back as it was.
#[test]
fn paths_and_names_are_given_as_toml_strings() {
    let odd = "/a \"b\"\\c\td\u{0}\u{1}\u{1f}\u{7f}\u{85}\né";
    let tools = DescantTools {
        program: odd,
        credential_file: odd,
        state_dir: odd,
        tools: "team",
    };
    let args = codex::launch(&tools, &[odd.to_owned()]).args;
    let mut checked = 0;
    for setting in args.iter().filter(|a| a.contains('=')) {
        let (key, value) = setting.split_once('=').unwrap();
        let parsed: toml_edit::Document<String> = format!("{key} = {value}")
            .parse()
            .unwrap_or_else(|e| panic!("{setting}: {e}"));
        if key.starts_with("mcp_servers.\"") {
            let servers = parsed["mcp_servers"].as_table().unwrap();
            assert_eq!(servers.iter().next().unwrap().0, odd);
            checked += 1;
        }
        let read = match key {
            "mcp_servers.descant.command" => parsed["mcp_servers"]["descant"]["command"].as_str(),
            "mcp_servers.descant.args" => parsed["mcp_servers"]["descant"]["args"]
                .as_array()
                .and_then(|a| a.get(2))
                .and_then(|v| v.as_str()),
            "mcp_servers.descant.env" => parsed["mcp_servers"]["descant"]["env"]
                .as_inline_table()
                .and_then(|t| t.get("DESCANT_STATE_DIR"))
                .and_then(|v| v.as_str()),
            _ => continue,
        };
        assert_eq!(read, Some(odd), "{setting}");
        checked += 1;
    }
    assert_eq!(checked, 4);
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
