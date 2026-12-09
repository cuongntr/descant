//! `descant hook claude-code <event>` on the hook inputs recorded from Claude Code 2.1.339,
//! against a daemon of the tree (FEAT-003/WP-003): a session's turn takes the Human's pending
//! mail and acknowledges it only when it completes with its batch's mark in the transcript
//! (AC-004 for Claude Code, without the real agent; AC-009), and with the daemon stopped every
//! hook prints nothing and exits 0 (AC-005 in part).
//!
//! The test process stands for the session's `claude` process: a hook is its child, as the
//! agent's hooks are children of `claude`.

use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

mod common;

use common::Home;

const KEY: &str = "0123456789abcdef0123456789abcdef";

fn recorded(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agents/tests/hooks/claude-code-2.1.339")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// A team with mail pending for the Human from a worker, and a Claude Code session attending
/// it, with its transcript.
struct Session {
    home: Home,
    id: String,
    transcript: PathBuf,
    peer: u64,
}

impl Session {
    /// Mail sent to the Human before any session attends (AC-009), then a session attends.
    fn attending() -> Self {
        let home = Home::new();
        home.ok(&["team", "found", "lead-peer"]);
        write_key(&home.state);
        let peer = home.start(&["peer"]);
        let session = Self {
            transcript: home.state.parent().unwrap().join("transcript.jsonl"),
            home,
            id: "7ed8b4bf-d28b-45f6-bb68-8d4cf83f6f58".into(),
            peer,
        };
        session.mail("1", "hello");
        let answer = session.call("team.attend", json!({"team": "lead-peer"}));
        assert_eq!(answer["result"]["attends"], "lead-peer", "{answer}");
        session
    }

    /// `body` from the worker to the Human.
    fn mail(&self, client_id: &str, body: &str) {
        let file = self
            .home
            .state
            .join(format!("workers/{}.credential", self.peer));
        let credential = std::fs::read_to_string(file).unwrap();
        let answer = self.raw(
            "send",
            &json!({"credential": credential.trim(), "to": "lead",
            "client_id": client_id, "body": body}),
        );
        assert!(answer.get("result").is_some(), "{answer}");
    }

    /// `method` as this session calls it, from the test process.
    fn call(&self, method: &str, mut params: Value) -> Value {
        params["session"] = json!({"key": KEY, "agent": "claude-code", "session_id": self.id,
            "process": std::process::id(), "directory": "/work"});
        self.raw(method, &params)
    }

    fn raw(&self, method: &str, params: &Value) -> Value {
        let mut raw = self.home.raw();
        raw.hello(descant_protocol::PROTOCOL_VERSION);
        raw.send(&json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params}))
    }

    /// The recorded input of `event`, for this session, its transcript and `prompt`.
    fn input(&self, event: &str, prompt: &str) -> String {
        let mut input: Value = serde_json::from_str(&recorded(&format!("{event}.json"))).unwrap();
        input["session_id"] = json!(self.id);
        input["transcript_path"] = json!(self.transcript);
        if input.get("prompt_id").is_some() {
            input["prompt_id"] = json!(prompt);
        }
        input.to_string()
    }

    fn hook(&self, event: &str, prompt: &str) -> Output {
        let out = self
            .home
            .hook("claude-code", event, &self.input(event, prompt));
        assert!(out.status.success(), "{event}: {}", common::stderr(&out));
        out
    }

    /// The person's prompt `prompt`: the context the hook gives the agent, if any.
    fn prompt(&self, prompt: &str) -> Option<String> {
        let out = self.hook("UserPromptSubmit", prompt);
        let text = String::from_utf8(out.stdout).unwrap();
        if text.trim().is_empty() {
            return None;
        }
        let answer: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            answer["hookSpecificOutput"]["hookEventName"],
            "UserPromptSubmit"
        );
        Some(
            answer["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap()
                .to_owned(),
        )
    }

    /// Claude Code writes `context` to the transcript, as it does a hook's context.
    fn seen(&self, context: &str) {
        let escaped = serde_json::to_string(context).unwrap();
        let line = recorded("transcript-attachment.jsonl")
            .replace("{CONTEXT}", &escaped[1..escaped.len() - 1]);
        let mut text = std::fs::read_to_string(&self.transcript).unwrap_or_default();
        text.push_str(&line);
        std::fs::write(&self.transcript, text).unwrap();
    }

    fn stop(&self, prompt: &str) {
        let out = self.hook("Stop", prompt);
        assert!(out.stdout.is_empty(), "{out:?}");
    }

    /// The mail pending for the Human, as `descant inbox` lists it: none while it is offered in
    /// an open turn, none once acknowledged.
    fn pending(&self) -> bool {
        !self.home.ok(&["inbox"]).contains("no mail")
    }
}

fn write_key(state: &Path) {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(state.join("attended.key"))
        .unwrap();
    std::io::Write::write_all(&mut file, KEY.as_bytes()).unwrap();
}

/// The mails of a batch the hook gave, with whether each is given again.
fn mails(context: &str) -> Vec<(String, bool)> {
    let start = context.find('[').unwrap();
    let end = context.rfind(']').unwrap();
    let list: Vec<Value> = serde_json::from_str(&context[start..=end]).unwrap();
    list.iter()
        .map(|m| {
            (
                m["text"].as_str().unwrap().to_owned(),
                m["given_again"].as_bool().unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_completed_turn_acknowledges_the_mail_pending_before_the_session_attended() {
    let session = Session::attending();
    assert_eq!(session.hook("SessionStart", "").stdout, b"");
    assert!(session.pending());
    let context = session.prompt("p1").expect("the batch");
    assert_eq!(mails(&context), [("hello".to_owned(), false)]);
    assert!(context.contains("descant-batch:"), "{context}");
    assert!(!session.pending(), "offered in the open turn");
    session.seen(&context);
    session.stop("p1");
    assert!(!session.pending(), "acknowledged");
    // A turn with nothing pending is given nothing, and its end settles nothing.
    assert_eq!(session.prompt("p2"), None);
    session.stop("p2");
}

#[test]
fn a_turn_the_next_prompt_interrupts_gives_its_mail_again() {
    let session = Session::attending();
    let first = session.prompt("p1").expect("the batch");
    session.seen(&first);
    // Interrupted: no `Stop`; the person's next prompt.
    let again = session.prompt("p2").expect("the batch again");
    assert_eq!(mails(&again), [("hello".to_owned(), true)]);
    // The first turn's `Stop`, late, settles nothing; the second completes.
    session.stop("p1");
    assert!(!session.pending());
    session.seen(&again);
    session.stop("p2");
    assert!(!session.pending());
    assert_eq!(session.prompt("p3"), None);
}

#[test]
fn a_turn_whose_mark_is_not_in_the_transcript_gives_its_mail_again() {
    let session = Session::attending();
    let first = session.prompt("p1").expect("the batch");
    // The hook's answer never reached the agent: the transcript holds an older mark only.
    session.seen("descant-batch:999:0123456789abcdef");
    session.stop("p1");
    assert!(session.pending());
    let again = session.prompt("p2").expect("the batch again");
    assert_eq!(mails(&again), [("hello".to_owned(), true)]);
    assert_ne!(first, again);
}

#[test]
fn a_session_that_ends_leaves_its_mail_to_be_given_again() {
    let mut session = Session::attending();
    session.prompt("p1").expect("the batch");
    assert_eq!(session.hook("SessionEnd", "p1").stdout, b"");
    assert!(session.pending());
    // The person's next session attends the team: the mail is given again.
    session.id = "the next session".into();
    let answer = session.call("team.attend", json!({"team": "lead-peer"}));
    assert_eq!(answer["result"]["attends"], "lead-peer", "{answer}");
    let again = session.prompt("q1").expect("the batch again");
    assert_eq!(mails(&again), [("hello".to_owned(), true)]);
    session.seen(&again);
    session.stop("q1");
    assert!(!session.pending());
}

#[test]
fn a_daemon_restart_leaves_the_open_turns_mail_to_be_given_again() {
    let session = Session::attending();
    let context = session.prompt("p1").expect("the batch");
    session.home.ok(&["daemon", "stop"]);
    session.home.ok(&["daemon", "start"]);
    session.seen(&context);
    // Its `Stop` comes after the restart ended the turn: it settles nothing.
    session.stop("p1");
    assert!(session.pending());
    let again = session.prompt("p2").expect("the batch again");
    assert_eq!(mails(&again), [("hello".to_owned(), true)]);
}

/// A session's process gone ends the session, and its open turn with it.
#[test]
fn a_session_whose_process_is_gone_leaves_its_mail_pending() {
    let mut session = Session::attending();
    let mut claude = std::process::Command::new("sleep")
        .arg("600")
        .spawn()
        .unwrap();
    // Another session of another process takes the team, and opens a turn.
    session.id = "another".into();
    let mut params = json!({"team": "lead-peer"});
    params["session"] = json!({"key": KEY, "agent": "claude-code", "session_id": "another",
        "process": claude.id(), "directory": "/work"});
    assert!(session.raw("team.attend", &params).get("result").is_some());
    params["agent_turn"] = json!("q1");
    let started = session.raw("session.turn_start", &params);
    assert!(started["result"]["batch"].is_string(), "{started}");
    assert!(!session.pending());
    claude.kill().unwrap();
    claude.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !session.pending() {
        assert!(Instant::now() < deadline, "the turn did not end");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn with_the_daemon_stopped_every_hook_prints_nothing_and_exits_0() {
    let session = Session::attending();
    session.home.ok(&["daemon", "stop"]);
    for event in ["SessionStart", "UserPromptSubmit", "Stop", "SessionEnd"] {
        let start = Instant::now();
        let out = session.hook(event, "p1");
        assert!(start.elapsed() < Duration::from_secs(2), "{event}");
        assert!(
            out.stdout.is_empty() && out.stderr.is_empty(),
            "{event}: {out:?}"
        );
    }
    // Nor without a key, or with input it cannot read.
    std::fs::remove_file(session.home.state.join("attended.key")).unwrap();
    session.home.ok(&["daemon", "start"]);
    let out = session.hook("UserPromptSubmit", "p1");
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    let out = session.home.hook("claude-code", "Stop", "not json");
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
}

/// A daemon that takes the connection and never answers is taken as absent within the hook's
/// deadline of a second per answer.
#[test]
fn a_daemon_that_does_not_answer_is_taken_as_absent() {
    let home = Home::new();
    std::fs::create_dir(&home.state).unwrap();
    common::chmod(&home.state, 0o700);
    write_key(&home.state);
    let socket = home.state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    common::chmod(&socket, 0o600);
    let held = std::thread::spawn(move || {
        let mut taken = Vec::new();
        for _ in 0..2 {
            taken.push(listener.accept().unwrap().0);
        }
        std::thread::sleep(Duration::from_secs(5));
        drop(taken);
    });
    let session = Session {
        home,
        id: "s".into(),
        transcript: PathBuf::from("/nonexistent"),
        peer: 0,
    };
    for event in ["UserPromptSubmit", "Stop"] {
        let start = Instant::now();
        let out = session.hook(event, "p1");
        assert!(start.elapsed() < Duration::from_secs(3), "{event}");
        assert!(
            out.stdout.is_empty() && out.stderr.is_empty(),
            "{event}: {out:?}"
        );
    }
    held.join().unwrap();
    // `Home` stops a daemon when dropped; there is none to stop.
    std::fs::remove_file(socket).unwrap();
}

/// A daemon that answers a byte at a time and never ends its line, or never takes the
/// connection at all, is taken as absent within the hook's deadline.
#[test]
fn a_daemon_that_trickles_or_never_accepts_is_taken_as_absent() {
    for trickle in [true, false] {
        let home = Home::new();
        std::fs::create_dir(&home.state).unwrap();
        common::chmod(&home.state, 0o700);
        write_key(&home.state);
        let socket = home.state.join("daemon.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        common::chmod(&socket, 0o600);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = std::sync::Arc::clone(&done);
        // Never accepting, the backlog is what takes the connection: fill it first.
        let mut filled = Vec::new();
        if !trickle {
            while let Ok(stream) = {
                let s = std::os::unix::net::UnixStream::connect(&socket);
                s.and_then(|s| s.set_nonblocking(true).map(|()| s))
            } {
                filled.push(stream);
                if filled.len() > 4096 {
                    break;
                }
            }
        }
        let held = std::thread::spawn(move || {
            if !trickle {
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(listener);
                return;
            }
            let (mut stream, _) = listener.accept().unwrap();
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                if std::io::Write::write_all(&mut stream, b" ").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        let session = Session {
            home,
            id: "s".into(),
            transcript: PathBuf::from("/nonexistent"),
            peer: 0,
        };
        let start = Instant::now();
        let out = session.hook("UserPromptSubmit", "p1");
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "trickle {trickle}"
        );
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        held.join().unwrap();
        drop(filled);
        std::fs::remove_file(socket).unwrap();
    }
}
