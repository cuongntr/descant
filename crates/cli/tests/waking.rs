//! Waking an idle Claude Code session (FEAT-003/WP-005): Claude Code's asynchronous `Stop`
//! hook, `descant hook claude-code Stop --wait`, run here as the agent runs it, holds
//! `session.wait` until the daemon of the tree wakes the session, then exits 2 with the wake's
//! text on stderr, which Claude Code gives the session as its next prompt.
//!
//! The test process stands for the session's `claude` process: every hook is its child.

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

mod common;

use common::session::{Session, mails};

/// A waiter, as Claude Code starts one at the end of the turn `prompt`.
struct Waiter(Child);

impl Waiter {
    fn start(session: &Session, prompt: &str) -> Self {
        let state = session.home.state.display().to_string();
        let mut child = Command::new(env!("CARGO_BIN_EXE_descant"))
            .args([
                "hook",
                "claude-code",
                "Stop",
                "--wait",
                "--state-dir",
                &state,
            ])
            .env_remove("DESCANT_STATE_DIR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(session.input("Stop", prompt).as_bytes())
            .unwrap();
        // Its call reaches the daemon before the test goes on.
        std::thread::sleep(Duration::from_millis(300));
        Self(child)
    }

    /// Whether it still waits after a moment.
    fn waits(&mut self) -> bool {
        std::thread::sleep(Duration::from_millis(700));
        self.0.try_wait().unwrap().is_none()
    }

    /// How it ended: the wake's text when it woke the session (exit 2), `None` when it was
    /// released (exit 0).
    fn ended(mut self) -> Option<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "the waiter did not end");
            std::thread::sleep(Duration::from_millis(20));
        };
        let read = |pipe: Option<&mut dyn std::io::Read>| {
            let mut text = String::new();
            if let Some(pipe) = pipe {
                pipe.read_to_string(&mut text).unwrap();
            }
            text
        };
        let stdout = read(self.0.stdout.as_mut().map(|p| p as &mut dyn std::io::Read));
        let stderr = read(self.0.stderr.as_mut().map(|p| p as &mut dyn std::io::Read));
        assert_eq!(stdout, "");
        match status.code() {
            Some(2) => Some(stderr),
            Some(0) => {
                assert_eq!(stderr, "");
                None
            }
            other => panic!("the waiter exited {other:?}: {stderr}"),
        }
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A session attending a team, idle after a completed turn that took what was pending.
fn idle() -> Session {
    let session = Session::attending();
    let batch = session.prompt("p0").unwrap();
    session.seen(&batch);
    session.stop("p0");
    assert!(!session.pending());
    session
}

/// The turn a wake starts: Claude Code gives the waiter's text as its prompt, as a `Stop`
/// hook's feedback. Gives the batch it took, if any.
fn wake_turn(session: &Session, prompt_id: &str, wake: &str) -> Option<String> {
    let mut input: Value =
        serde_json::from_str(&session.input("UserPromptSubmit", prompt_id)).unwrap();
    input["prompt"] = json!(format!(
        "Stop hook feedback:\n[descant hook claude-code Stop --wait]: {wake}"
    ));
    let out = session
        .home
        .hook("claude-code", "UserPromptSubmit", &input.to_string());
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    (!text.trim().is_empty()).then(|| {
        let answer: Value = serde_json::from_str(&text).unwrap();
        answer["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_owned()
    })
}

/// The reasons the waiting view gives for the team's mail to the Human.
fn reasons(session: &Session) -> Vec<String> {
    let mut raw = session.home.raw();
    raw.hello(descant_protocol::PROTOCOL_VERSION);
    let answer = raw.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "status",
        "params": {"credential": session.home.credential()}}));
    answer["result"]["teams"][0]["waiting"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .filter(|item| item["mail"].is_u64() && item["party"] == 1)
        .map(|item| item["reason"].as_str().unwrap().to_owned())
        .collect()
}

/// The turn before round `round`'s wake: the session's first, or the wake's turn before it.
fn last(round: usize) -> String {
    if round == 1 {
        "p0".to_owned()
    } else {
        format!("w{}", round - 1)
    }
}

/// A wake, at the end of the turn `last`, then its turn `w<round>` taking the batch and
/// completing: the wake's text.
fn woken_round(session: &Session, round: usize, last: &str) -> String {
    let waiter = Waiter::start(session, last);
    session.mail(&format!("m{round}"), &format!("reply {round}"));
    let wake = waiter.ended().expect("woken");
    let batch = wake_turn(session, &format!("w{round}"), &wake).expect("a batch");
    assert_eq!(mails(&batch), [(format!("reply {round}"), false)]);
    session.seen(&batch);
    session.stop(&format!("w{round}"));
    wake
}

#[test]
fn mail_sent_while_the_session_is_idle_wakes_it_once() {
    let session = idle();
    let mut waiter = Waiter::start(&session, "p0");
    assert!(waiter.waits(), "nothing pending: no wake");

    session.mail("2", "two");
    let wake = waiter.ended().expect("woken");
    assert!(wake.starts_with("Descant: new mail for you"), "{wake}");
    assert!(wake.contains("descant-wake:"), "{wake}");
    assert_eq!(reasons(&session), ["woken"]);

    // A waiter come before the wake's turn starts gives no second wake.
    let mut again = Waiter::start(&session, "p0");
    assert!(again.waits());

    // The wake's turn takes the mail, and releases the waiter with no wake.
    let batch = wake_turn(&session, "w1", &wake).unwrap();
    assert_eq!(mails(&batch), [("two".to_owned(), false)]);
    assert_eq!(again.ended(), None);
    session.seen(&batch);
    session.stop("w1");
    assert!(!session.pending());
    let mut after = Waiter::start(&session, "w1");
    assert!(after.waits(), "the mail is taken: no second wake");
}

#[test]
fn mail_sent_during_a_turn_with_none_wakes_the_session_at_its_end() {
    let session = idle();
    let earlier = Waiter::start(&session, "p0");
    // The person's prompt finds nothing pending: a turn with no batch, and the waiter of the
    // turn before is released.
    assert_eq!(session.prompt("p1"), None);
    assert_eq!(earlier.ended(), None);
    // The waiter of the turn before, reaching the daemon only now, is released at once.
    assert_eq!(Waiter::start(&session, "p0").ended(), None);

    session.mail("2", "during");
    assert_eq!(reasons(&session), ["after_turn"]);
    // A waiter of this turn come before its end does not wake it.
    let mut waiter = Waiter::start(&session, "p1");
    assert!(waiter.waits(), "busy: no wake before the turn's end");

    session.stop("p1");
    assert!(waiter.ended().is_some(), "woken at the turn's end");
}

#[test]
fn after_clear_the_earlier_sessions_waiter_wakes_nothing() {
    let mut session = idle();
    let waiter = Waiter::start(&session, "p0");
    // `/clear`: a new session in the same process takes the place of the earlier one.
    session.id = "8f00c0de-0000-4000-8000-000000000002".into();
    assert_eq!(session.hook("SessionStart", "").stdout, b"");
    assert_eq!(waiter.ended(), None, "released, not woken");

    // The new session attends the team; mail for it wakes nothing of the earlier one's.
    session.mail("2", "after clear");
    let mut fresh = Waiter::start(&session, "p0");
    assert!(fresh.waits(), "the new session has shown no turn yet");
    assert_eq!(reasons(&session), ["not_woken_unknown"]);
}

#[test]
fn after_a_daemon_restart_no_wake_comes_until_the_session_shows_a_turn() {
    let session = idle();
    let mut waiter = Waiter::start(&session, "p0");
    session.home.ok(&["daemon", "stop"]);
    assert!(
        waiter.waits(),
        "the waiter calls again while the daemon is down"
    );
    session.home.ok(&["daemon", "start"]);
    // The worker stopped with the daemon: started again, it can reply.
    let peer = session.peer.to_string();
    session.home.ok(&["start", "--again", &peer]);
    // The waiter is back; the session's state is unknown.
    std::thread::sleep(Duration::from_secs(3));
    session.mail("2", "after restart");
    assert!(waiter.waits(), "unknown since the daemon started: no wake");
    assert_eq!(reasons(&session), ["not_woken_unknown"]);

    // The person's next prompt takes the mail, and releases the waiter.
    let batch = session.prompt("p1").unwrap();
    assert_eq!(mails(&batch), [("after restart".to_owned(), false)]);
    assert_eq!(waiter.ended(), None);
}

/// The design's case: the daemon restarted during a live turn, then mail sent, gives no wake
/// before that turn's end, and the view says the session's state is unknown.
#[test]
fn a_daemon_restart_during_a_live_turn_gives_no_wake_before_its_end() {
    let session = idle();
    assert_eq!(session.prompt("p1"), None);
    session.home.ok(&["daemon", "stop"]);
    session.home.ok(&["daemon", "start"]);
    let peer = session.peer.to_string();
    session.home.ok(&["start", "--again", &peer]);
    session.mail("2", "during the live turn");
    assert_eq!(reasons(&session), ["not_woken_unknown"]);
    // A waiter of the live turn, come early, does not wake it.
    let mut waiter = Waiter::start(&session, "p1");
    assert!(waiter.waits(), "unknown: no wake before the turn's end");
    // The turn's end shows the session idle: then it is woken.
    session.stop("p1");
    let wake = waiter.ended().expect("woken at the turn's end");
    let batch = wake_turn(&session, "w1", &wake).unwrap();
    assert_eq!(mails(&batch), [("during the live turn".to_owned(), false)]);
}

#[test]
fn a_waiters_call_closing_makes_the_view_say_not_woken() {
    let session = idle();
    let mut waiter = Waiter::start(&session, "p0");
    waiter.0.kill().unwrap();
    waiter.0.wait().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    session.mail("2", "unwoken");
    assert_eq!(reasons(&session), ["not_woken_no_waiter"]);
    // The person's next prompt takes it.
    let batch = session.prompt("p1").unwrap();
    assert_eq!(mails(&batch), [("unwoken".to_owned(), false)]);
}

/// Decision 8, with a worker that always replies: the tenth wake is the last until the
/// person's next prompt, and the view says why.
#[test]
fn the_tenth_wake_in_a_row_is_the_last_until_the_persons_prompt() {
    let session = idle();
    for round in 1..=10 {
        woken_round(&session, round, &last(round));
    }
    let mut waiter = Waiter::start(&session, "w10");
    session.mail("m11", "reply 11");
    assert!(waiter.waits(), "no eleventh wake");
    assert_eq!(reasons(&session), ["not_woken_wakes"]);

    // The person's prompt takes the mail and starts the count again.
    let batch = session.prompt("p1").unwrap();
    assert_eq!(waiter.ended(), None);
    session.seen(&batch);
    session.stop("p1");
    woken_round(&session, 12, "p1");
}

/// A person's prompt between a wake and its turn starts the count again once: the wake's own
/// turn, coming after, does not.
#[test]
fn a_persons_prompt_between_a_wake_and_its_turn_resets_the_count_once() {
    let session = idle();
    for round in 1..=9 {
        woken_round(&session, round, &last(round));
    }
    // The tenth wake, and the person types before its turn starts.
    let waiter = Waiter::start(&session, "w9");
    session.mail("m10", "reply 10");
    let tenth = waiter.ended().expect("the tenth wake");
    let batch = session.prompt("p1").unwrap();
    session.seen(&batch);
    session.stop("p1");
    // One wake since the person's prompt.
    woken_round(&session, 11, "p1");
    // The tenth wake's own turn, late, holds its mark: it is not the person's.
    assert_eq!(wake_turn(&session, "w10", &tenth), None);
    session.stop("w10");
    // So nine more wakes, ten since the person's prompt, are the last.
    woken_round(&session, 12, "w10");
    for round in 13..=20 {
        woken_round(&session, round, &last(round));
    }
    let mut waiter = Waiter::start(&session, "w20");
    session.mail("m21", "reply 21");
    assert!(waiter.waits(), "ten wakes since the person's prompt");
    assert_eq!(reasons(&session), ["not_woken_wakes"]);
}

/// Waiters held, one per session, more than the daemon's 128 connections, keep no call out: a
/// held waiter gives its connection's slot back.
#[test]
fn held_waiters_keep_no_call_out() {
    let session = idle();
    let mut held = Vec::new();
    for n in 0..130 {
        let mut raw = session.home.raw();
        raw.hello(descant_protocol::PROTOCOL_VERSION);
        let call = json!({"jsonrpc": "2.0", "id": 2, "method": "session.wait", "params":
            {"session": {"key": common::session::KEY, "agent": "codex",
             "session_id": format!("codex-{n}"), "directory": "/work"}}});
        writeln!(raw.writer, "{call}").unwrap();
        held.push(raw);
    }
    std::thread::sleep(Duration::from_millis(500));
    // The CLI, a hook and a worker are still served.
    assert!(session.home.ok(&["inbox"]).contains("no mail"));
    assert_eq!(session.prompt("p1"), None);
    session.mail("2", "still served");
    assert_eq!(reasons(&session), ["after_turn"]);
}
