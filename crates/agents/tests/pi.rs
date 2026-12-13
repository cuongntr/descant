//! The pi mapping against records recorded from the real agent (pi 1.8.0, model
//! `openai/gpt-6-luna` at thinking level low, Linux, with the worker's launch arguments and
//! Descant's extension) and against forged records.
//!
//! The recordings are in `tests/transcripts/pi/`, one record as the worker wrote it per line;
//! `record.py` records them again, cut to the fields Descant reads, so that nothing of the
//! recording machine is kept.

use descant_agents::pi::{self, Busy, Event, Paths, Session};
use descant_agents::{Delivery, Standing};
use descant_domain::ids::{MailId, ParticipantId, TurnId};
use descant_domain::mail::{Body, Label};
use descant_domain::score::{Permissions, RoleName};
use descant_domain::turn::{FailureClass, OpenTurn, Outcome, Settlement, UnfinishedReason};
use serde_json::{Value, json};

const PATHS: Paths<'static> = Paths {
    extension: "/work/state/pi/descant-pi.js",
    credential_file: "/work/state/workers/7.credential",
    state_dir: "/work/state",
    card_file: Some("/work/state/workers/7.card"),
    tools: "team,send,start,retry,ask,hand_back,assignments",
};

/// How the daemon's per-worker task would settle what the worker reported.
#[derive(Debug, PartialEq, Eq)]
enum Settled {
    Completed,
    Unfinished(UnfinishedReason),
    /// An end naming another turn: it settles nothing.
    Stray,
    /// pi started no run: the turn ends unfinished and the worker is stopped.
    NotStarted,
}

const INTERRUPTED: Settled = Settled::Unfinished(UnfinishedReason::Reported(Outcome::Interrupted));
const FAILED: Settled = Settled::Unfinished(UnfinishedReason::Reported(Outcome::Failed));

fn transcript(name: &str) -> String {
    let path = format!(
        "{}/tests/transcripts/pi/{name}.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// One mail, as a batch: its line and the id its turn is bound to.
fn deliver(session: &mut Session) -> Result<(String, descant_domain::ids::AgentTurnId), Busy> {
    let role = RoleName::new("lead").unwrap();
    let body = Body::new("hello");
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

/// What one replay saw.
#[derive(Debug, Default)]
struct Replay {
    settled: Vec<Settled>,
    refused: Vec<String>,
    replies: Vec<Value>,
    written: Vec<Value>,
    others: usize,
    /// The words of each in-turn wait on the provider.
    waiting: Vec<String>,
    /// Each reported end's failure class.
    failures: Vec<Option<FailureClass>>,
}

/// Replays `records` as the per-worker task does: a batch is given first and again after each
/// turn ends, up to `batches`, each bound at once to the id the session gives; each reported
/// end is given to the open turn. A turn still open when the records end belongs to a process
/// that exited.
fn replay(records: &str, batches: u64) -> Replay {
    let worker = ParticipantId::new(7);
    let mut session = Session::new();
    let mut seen = Replay::default();
    let mut given = 0;
    let mut open: Option<OpenTurn> = None;
    let mut give = |session: &mut Session, seen: &mut Replay, open: &mut Option<OpenTurn>| {
        if given < batches {
            given += 1;
            let (line, id) = deliver(session).unwrap();
            seen.written.push(serde_json::from_str(&line).unwrap());
            *open = Some(OpenTurn::restore(TurnId::new(given), worker, Some(id)));
        }
    };
    give(&mut session, &mut seen, &mut open);
    for line in records.lines() {
        let read = session.read(line);
        seen.replies.extend(
            read.reply
                .iter()
                .map(|r| serde_json::from_str::<Value>(r).unwrap()),
        );
        match read.event {
            Event::TurnEnded(end) => {
                seen.failures.push(end.failure.as_ref().map(|f| f.class));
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
                give(&mut session, &mut seen, &mut open);
            }
            Event::NotStarted(_) => {
                open = None;
                seen.settled.push(Settled::NotStarted);
            }
            Event::Refused { tool } => seen.refused.push(tool),
            Event::ProviderWaiting(words) => seen.waiting.push(words.as_str().to_owned()),
            Event::Unreadable => panic!("unreadable: {line}"),
            Event::Other => seen.others += 1,
        }
    }
    seen
}

#[test]
fn a_completed_run_completes_its_turn() {
    let seen = replay(&transcript("completed"), 1);
    assert_eq!(seen.settled, [Settled::Completed]);
    assert!(seen.refused.is_empty() && seen.replies.is_empty());
    assert_eq!(seen.written[0]["type"], "prompt");
    assert_eq!(seen.written[0]["id"], "descant-1");
    let message = seen.written[0]["message"].as_str().unwrap();
    assert!(
        message.starts_with("Mail from your team in Descant"),
        "{message}"
    );
}

#[test]
fn two_prompts_in_one_process_complete_one_turn_each() {
    let seen = replay(&transcript("two-prompts"), 2);
    assert_eq!(seen.settled, [Settled::Completed, Settled::Completed]);
    assert_eq!(seen.written[1]["id"], "descant-2");
}

#[test]
fn a_refused_tool_is_answered_no_and_the_turn_completes() {
    let seen = replay(&transcript("refused"), 1);
    assert_eq!(seen.settled, [Settled::Completed]);
    assert_eq!(seen.refused, ["bash"]);
    let id = transcript("refused")
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["type"] == "extension_ui_request")
        .unwrap()["id"]
        .clone();
    assert_eq!(
        seen.replies,
        [json!({"type": "extension_ui_response", "id": id, "confirmed": false})]
    );
}

#[test]
fn an_allowed_tool_asks_nothing() {
    let seen = replay(&transcript("allowed"), 1);
    assert_eq!(seen.settled, [Settled::Completed]);
    assert!(seen.refused.is_empty() && seen.replies.is_empty());
}

#[test]
fn an_interrupted_run_is_interrupted_whenever_it_was_aborted() {
    for name in [
        "interrupted-before-output",
        "interrupted-during-output",
        "interrupted-in-tool",
    ] {
        assert_eq!(
            replay(&transcript(name), 1).settled,
            [INTERRUPTED],
            "{name}"
        );
    }
}

/// The provider failed the run: pi settles it with `aborted: false`, and its last assistant
/// message stopped with `error`.
#[test]
fn a_run_the_provider_failed_did_not_complete() {
    let seen = replay(&transcript("failed"), 1);
    assert_eq!(seen.settled, [FAILED]);
    // Recorded without its words: not known to be the provider's.
    assert_eq!(seen.failures, [Some(FailureClass::Other)]);
}

/// FEAT-004/WP-021 on WP-001's recordings, the provider overloaded (503) and unreachable: pi
/// retries three times, each reported, then settles the run failed, the provider's.
#[test]
fn a_run_the_provider_failed_is_the_providers_and_its_retries_are_reported() {
    for (name, words) in [
        ("provider-overloaded", "503: "),
        ("provider-unreachable", "ECONNREFUSED"),
    ] {
        let seen = replay(&transcript(name), 1);
        assert_eq!(
            seen.settled,
            [Settled::Unfinished(UnfinishedReason::ProviderFailed)],
            "{name}"
        );
        assert_eq!(seen.failures, [Some(FailureClass::Provider)], "{name}");
        assert_eq!(seen.waiting.len(), 3, "{name}: {:?}", seen.waiting);
        assert!(seen.waiting.iter().all(|w| w.contains(words)), "{name}");
    }
    // A token limit is not the provider's.
    let limited = transcript("provider-overloaded")
        .replace("503: ", "context_length_exceeded: ")
        .replace("overloaded", "too long");
    let seen = replay(&limited, 1);
    assert_eq!(seen.settled, [FAILED]);
    assert_eq!(seen.failures, [Some(FailureClass::Other)]);
}

/// A run completes only when its last assistant message stopped with `stop` and it was not
/// aborted; any other ending, a missing or ill-typed field included, did not complete.
#[test]
fn only_a_run_that_stopped_and_was_not_aborted_completes() {
    let assistant = |stop: &str| {
        json!({"type": "message_end", "message": {"role": "assistant", "stopReason": stop}})
            .to_string()
    };
    let settled = |aborted: Value| json!({"type": "agent_settled", "aborted": aborted}).to_string();
    let no_aborted = json!({"type": "agent_settled"}).to_string();
    let cases: [(Vec<String>, Settled); 8] = [
        (
            vec![assistant("stop"), settled(json!(false))],
            Settled::Completed,
        ),
        (vec![assistant("stop"), settled(json!(true))], INTERRUPTED),
        (
            vec![assistant("aborted"), settled(json!(false))],
            INTERRUPTED,
        ),
        (vec![assistant("error"), settled(json!(false))], FAILED),
        (vec![assistant("length"), settled(json!(false))], FAILED),
        (vec![assistant("stop"), settled(json!("false"))], FAILED),
        (vec![assistant("stop"), no_aborted], FAILED),
        // No assistant message at all.
        (vec![settled(json!(false))], FAILED),
    ];
    for (lines, expected) in cases {
        let seen = replay(&lines.join("\n"), 1);
        assert_eq!(seen.settled, [expected], "{lines:?}");
    }
    // The last assistant message counts, not an earlier one.
    let seen = replay(
        &[assistant("error"), assistant("stop"), settled(json!(false))].join("\n"),
        1,
    );
    assert_eq!(seen.settled, [Settled::Completed]);
    // A stop of a message not the assistant's counts for nothing.
    let user = json!({"type": "message_end", "message": {"role": "user", "stopReason": "stop"}});
    let seen = replay(&[user.to_string(), settled(json!(false))].join("\n"), 1);
    assert_eq!(seen.settled, [FAILED]);
}

/// A settle with no turn open, as after the process's own work, settles nothing; nor does an
/// assistant message before the batch count for the batch's turn.
#[test]
fn a_settle_with_no_turn_open_settles_nothing() {
    let mut session = Session::new();
    let settled = json!({"type": "agent_settled", "aborted": false}).to_string();
    assert_eq!(session.read(&settled).event, Event::Other);
    let stopped =
        json!({"type": "message_end", "message": {"role": "assistant", "stopReason": "stop"}});
    assert_eq!(session.read(&stopped.to_string()).event, Event::Other);
    let (_, id) = deliver(&mut session).unwrap();
    // The message before the batch is not this turn's.
    let end = session.read(&settled).event;
    assert_eq!(
        end,
        Event::TurnEnded(descant_domain::turn::ReportedEnd {
            agent_turn: Some(id),
            outcome: Outcome::Failed,
            failure: None,
        })
    );
}

/// No batch is written while a run is open, since pi would queue it into that run.
#[test]
fn no_batch_is_given_while_a_run_is_open() {
    let mut session = Session::new();
    let (_, first) = deliver(&mut session).unwrap();
    assert_eq!(session.can_deliver(), Err(Busy::TurnOpen));
    assert_eq!(deliver(&mut session).unwrap_err(), Busy::TurnOpen);
    session.read(&json!({"type": "agent_settled", "aborted": true}).to_string());
    let (_, second) = deliver(&mut session).unwrap();
    assert_ne!(first, second);
    assert_eq!(first, pi::turn_id(0));
    assert_eq!(second, pi::turn_id(1));
}

/// A prompt pi refuses, or answers without starting a run, ends the turn as not started; the
/// answer to another command or prompt is nothing to it.
#[test]
fn a_prompt_that_started_no_run_is_not_started() {
    let answers = [
        json!({"type": "response", "id": "descant-1", "command": "prompt", "success": false,
               "error": "busy"}),
        json!({"type": "response", "id": "descant-1", "command": "prompt", "success": true,
               "data": {"disposition": "queued"}}),
        json!({"type": "response", "id": "descant-1", "command": "prompt", "success": true,
               "data": {"disposition": "handled"}}),
        json!({"type": "response", "id": "descant-1", "command": "prompt", "success": true}),
    ];
    for answer in answers {
        let mut session = Session::new();
        deliver(&mut session).unwrap();
        let event = session.read(&answer.to_string()).event;
        assert!(matches!(event, Event::NotStarted(_)), "{answer}: {event:?}");
        assert_eq!(session.can_deliver(), Ok(()), "{answer}");
    }
    let mut session = Session::new();
    deliver(&mut session).unwrap();
    for other in [
        json!({"type": "response", "id": "descant-9", "command": "prompt", "success": false}),
        json!({"type": "response", "id": "descant-1", "command": "abort", "success": false}),
        json!({"type": "response", "id": "descant-1", "command": "prompt", "success": true,
               "data": {"disposition": "started"}}),
    ] {
        assert_eq!(
            session.read(&other.to_string()).event,
            Event::Other,
            "{other}"
        );
    }
    assert_eq!(session.can_deliver(), Err(Busy::TurnOpen));
}

/// Descant's question is answered no; any other dialog is cancelled; a notification, or a
/// dialog without an id, is answered nothing. Only a tool's name is kept.
#[test]
fn the_extensions_questions_are_answered() {
    let mut session = Session::new();
    let ask = |method: &str, title: &str, message: &str| {
        json!({"type": "extension_ui_request", "id": "q1", "method": method, "title": title,
               "message": message})
        .to_string()
    };
    let read = session.read(&ask("confirm", "descant: permission", "write"));
    assert_eq!(
        read.event,
        Event::Refused {
            tool: "write".into()
        }
    );
    assert_eq!(
        read.reply,
        Some(format!(
            "{}\n",
            json!({"type": "extension_ui_response", "id": "q1", "confirmed": false})
        ))
    );
    // What is not a tool's name is not kept.
    let read = session.read(&ask(
        "confirm",
        "descant: permission",
        "rm -rf /; echo secret",
    ));
    assert_eq!(
        read.event,
        Event::Refused {
            tool: "a tool".into()
        }
    );
    for method in ["confirm", "select", "input", "editor"] {
        let read = session.read(&ask(method, "something else", "?"));
        assert_eq!(read.event, Event::Other, "{method}");
        assert_eq!(
            read.reply,
            Some(format!(
                "{}\n",
                json!({"type": "extension_ui_response", "id": "q1", "cancelled": true})
            )),
            "{method}"
        );
    }
    let read = session.read(&ask("notify", "descant: permission", "bash"));
    assert_eq!((read.event, read.reply), (Event::Other, None));
    let no_id = json!({"type": "extension_ui_request", "method": "confirm",
                       "title": "descant: permission", "message": "bash"});
    let read = session.read(&no_id.to_string());
    assert_eq!((read.event, read.reply), (Event::Other, None));
}

#[test]
fn a_line_that_is_not_one_object_is_unreadable() {
    let mut session = Session::new();
    for line in ["", "not json", "[1]", "\"text\""] {
        assert_eq!(session.read(line).event, Event::Unreadable, "{line}");
    }
}

#[test]
fn the_worker_runs_none_of_the_humans_configuration_and_descants_extension() {
    let launch = pi::launch(Some("openai/gpt-6-luna:low"), &PATHS);
    assert_eq!(launch.program, "pi");
    let args = launch.args.join(" ");
    for flag in [
        "--mode rpc",
        "--no-session",
        "--no-extensions",
        "--no-skills",
        "--no-prompt-templates",
        "--no-themes",
        "--no-mcp",
        "--no-approve",
        "--offline",
        "-e /work/state/pi/descant-pi.js",
        // pi's own tools, then Descant's the daemon chose for the role.
        "--tools read,bash,edit,write,team,send,start,retry,ask,hand_back,assignments --",
        "--model openai/gpt-6-luna:low",
    ] {
        assert!(args.contains(flag), "{flag}: {args}");
    }
    assert!(
        !pi::launch(None, &PATHS)
            .args
            .contains(&"--model".to_owned())
    );
    // Nothing secret in the arguments: only paths.
    assert_eq!(
        pi::environment(&PATHS, Permissions::Refuse),
        [
            ("DESCANT_STATE_DIR".to_owned(), "/work/state".to_owned()),
            (
                "DESCANT_CREDENTIAL_FILE".to_owned(),
                "/work/state/workers/7.credential".to_owned()
            ),
            (
                "DESCANT_TOOLS".to_owned(),
                "team,send,start,retry,ask,hand_back,assignments".to_owned()
            ),
            ("DESCANT_PERMISSIONS".to_owned(), "refuse".to_owned()),
        ]
    );
    assert_eq!(pi::environment(&PATHS, Permissions::Allow)[3].1, "allow");
    // A role without work rights: pi's tools and Descant's four.
    let talk = Paths {
        tools: "team,send,start,retry",
        ..PATHS
    };
    assert_eq!(
        pi::tools(&talk),
        "read,bash,edit,write,team,send,start,retry"
    );
    let none = Paths { tools: "", ..PATHS };
    assert_eq!(pi::tools(&none), pi::OWN_TOOLS);
}

/// FEAT-004/WP-013: a writer's environment is a worker's and `DESCANT_WRITER=1`, by which
/// Descant's extension lets a writer refusing permissions commit without asking.
#[test]
fn a_writers_environment_says_it_writes() {
    for permissions in [Permissions::Refuse, Permissions::Allow] {
        let mut expected = pi::environment(&PATHS, permissions);
        expected.push(("DESCANT_WRITER".to_owned(), "1".to_owned()));
        assert_eq!(pi::writer_environment(&PATHS, permissions), expected);
    }
}

#[test]
fn the_extension_is_embedded_and_registers_the_tools() {
    assert!(pi::EXTENSION.starts_with("// Descant's extension for pi"));
    for tool in ["\"team\"", "\"send\"", "\"start\"", pi::PERMISSION_TITLE] {
        assert!(pi::EXTENSION.contains(tool), "{tool}");
    }
}

#[test]
fn the_version_is_the_first_word_and_stands_as_listed() {
    assert_eq!(pi::read_version("1.8.0\n"), Some("1.8.0".into()));
    assert_eq!(pi::read_version("pi\n"), None);
    assert_eq!(pi::standing("1.8.0", &[]), Standing::Tested);
    assert_eq!(pi::standing("1.9.0", &[]), Standing::Tested);
    assert_eq!(pi::standing("1.10.0", &[]), Standing::Untested);
    assert_eq!(
        pi::standing("1.8.0", &[("1.8.0", "a reason")]),
        Standing::Breaking("a reason")
    );
}
