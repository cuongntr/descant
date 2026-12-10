//! `descant hook claude-code <event>` on the hook inputs recorded from Claude Code 2.1.339,
//! against a daemon of the tree (FEAT-003/WP-003): a session's turn takes the Human's pending
//! mail and acknowledges it only when it completes with its batch's mark in the transcript
//! (AC-004 for Claude Code, without the real agent; AC-009), and with the daemon stopped every
//! hook prints nothing and exits 0 (AC-005 in part).
//!
//! The test process stands for the session's `claude` process: a hook is its child, as the
//! agent's hooks are children of `claude`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::json;

mod common;

use common::Home;
use common::session::{self, KEY, Session, mails, write_key};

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
        agent: session::CLAUDE_CODE,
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

/// A daemon that answers a byte at a time and never ends its line is taken as absent within
/// the hook's deadline of three seconds in all.
#[test]
fn a_daemon_that_trickles_its_answer_is_taken_as_absent() {
    let home = Home::new();
    std::fs::create_dir(&home.state).unwrap();
    common::chmod(&home.state, 0o700);
    write_key(&home.state);
    let socket = home.state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    common::chmod(&socket, 0o600);
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = std::sync::Arc::clone(&done);
    let held = std::thread::spawn(move || {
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
        agent: session::CLAUDE_CODE,
        id: "s".into(),
        transcript: PathBuf::from("/nonexistent"),
        peer: 0,
    };
    let start = Instant::now();
    let out = session.hook("UserPromptSubmit", "p1");
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    held.join().unwrap();
    // `Home` stops a daemon when dropped; there is none to stop.
    std::fs::remove_file(socket).unwrap();
}
