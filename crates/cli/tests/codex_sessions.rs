//! An attended Codex session (FEAT-003/WP-008): `descant hook codex <event>` on the hook inputs
//! recorded from Codex 0.163.0, against a daemon of the tree, with Codex's `Interrupt` ending a
//! turn unfinished; and the daemon waking an idle Codex session by running `codex queue`, here
//! a stand-in on the daemon's `PATH` that writes each call to a log, once per wake.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

mod common;

use common::chmod;
use common::mcp::Mcp;
use common::session::{CODEX, Session, mails};

/// A Codex session attending a team, with a stand-in `codex` on the session's `PATH` whose
/// `queue` writes its `CODEX_HOME` and arguments to [`queued`] and does what the file
/// `behaviour` says: exit 1, answer late, or leave a process behind. Another `codex`, on the
/// daemon's `PATH` only, must never run.
fn attending() -> Session {
    let session = Session::attending_as(CODEX);
    let dir = session.home.state.parent().unwrap().to_owned();
    let wrong = session.home.bin.join("codex");
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n",
        dir.join("wrong-codex.log").display()
    );
    std::fs::write(&wrong, script).unwrap();
    chmod(&wrong, 0o755);
    std::fs::create_dir(session.home.session_bin()).unwrap();
    let codex = session.home.session_bin().join("codex");
    let script = format!(
        "#!/bin/sh\n\
         [ \"$1\" = queue ] || exit 3\n\
         printf '%s|%s\\n' \"$CODEX_HOME\" \"$*\" >> '{log}'\n\
         case \"$(cat '{behaviour}' 2>/dev/null)\" in\n\
           fail) echo 'error: thread not found' >&2; exit 1 ;;\n\
           slow) sleep 5 ;;\n\
           orphan) sleep 30 >&2 & echo $! > '{orphan}'; echo 'error: left' >&2; exit 1 ;;\n\
         esac\n",
        log = dir.join("queued.log").display(),
        behaviour = dir.join("behaviour").display(),
        orphan = dir.join("orphan.pid").display(),
    );
    std::fs::write(&codex, script).unwrap();
    chmod(&codex, 0o755);
    session
}

/// Every `codex queue` run so far, as the stand-in logged it; none of the daemon's own.
fn queued(session: &Session) -> Vec<String> {
    let dir = session.home.state.parent().unwrap();
    assert!(
        !dir.join("wrong-codex.log").exists(),
        "the daemon ran the `codex` of its own PATH"
    );
    let log = dir.join("queued.log");
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// [`queued`], once it has `count` runs; and it keeps that many for a moment.
fn queued_runs(session: &Session, count: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while queued(session).len() < count {
        assert!(
            Instant::now() < deadline,
            "{count} runs of `codex queue`, not {:?}",
            queued(session)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(300));
    let runs = queued(session);
    assert_eq!(runs.len(), count, "{runs:?}");
    runs
}

fn behave(session: &Session, how: &str) {
    let file = session.home.state.parent().unwrap().join("behaviour");
    std::fs::write(file, how).unwrap();
}

/// The wake's message in a `codex queue` run, which checks it ran for this session, under its
/// `CODEX_HOME`.
fn message(session: &Session, run: &str) -> String {
    let (home, args) = run.split_once('|').unwrap();
    assert_eq!(PathBuf::from(home), session.home.codex_home());
    let prefix = format!("queue --thread {} --message ", session.id);
    let message = args
        .strip_prefix(&prefix)
        .unwrap_or_else(|| panic!("{run}"));
    assert!(message.starts_with("Descant: new mail."), "{message}");
    assert!(message.contains("descant-wake:"), "{message}");
    message.to_owned()
}

/// A session idle after a completed turn that took what was pending.
fn idle() -> Session {
    let session = attending();
    let batch = session.prompt("p0").unwrap();
    session.seen(&batch);
    session.stop("p0");
    assert!(!session.pending());
    session
}

/// The turn a wake starts: Codex gives the queued message as its prompt. Gives the batch it
/// took, if any.
fn wake_turn(session: &Session, turn: &str, wake: &str) -> Option<String> {
    let mut input: Value = serde_json::from_str(&session.input("UserPromptSubmit", turn)).unwrap();
    input["prompt"] = json!(wake);
    let out = session
        .home
        .hook(CODEX, "UserPromptSubmit", &input.to_string());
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

/// The waiting view's items for the team's mail to the Human: reason, and words.
fn waiting(session: &Session) -> Vec<(String, String)> {
    let mut raw = session.home.raw();
    raw.hello(descant_protocol::PROTOCOL_VERSION);
    let answer = raw.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "status",
        "params": {"credential": session.home.credential()}}));
    answer["result"]["teams"][0]["waiting"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .filter(|item| item["mail"].is_u64() && item["party"] == 1)
        .map(|item| {
            (
                item["reason"].as_str().unwrap().to_owned(),
                item["detail"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn reasons(session: &Session) -> Vec<String> {
    waiting(session).into_iter().map(|(code, _)| code).collect()
}

/// A wake at the end of the turn before, then its turn `w<round>` taking the batch and
/// completing: the wake's message.
fn woken_round(session: &Session, round: usize, runs_before: usize) -> String {
    session.mail(&format!("m{round}"), &format!("reply {round}"));
    let runs = queued_runs(session, runs_before + 1);
    let wake = message(session, &runs[runs_before]);
    let batch = wake_turn(session, &format!("w{round}"), &wake).expect("a batch");
    assert_eq!(mails(&batch), [(format!("reply {round}"), false)]);
    session.seen(&batch);
    session.stop(&format!("w{round}"));
    wake
}

/// The worker stopped with the daemon: started again, it can reply.
fn restart(session: &Session) {
    session.home.ok(&["daemon", "start"]);
    let peer = session.peer.to_string();
    session.home.ok(&["start", "--again", &peer]);
}

#[test]
fn a_completed_turn_acknowledges_the_mail_pending_before_the_session_attended() {
    let session = attending();
    assert_eq!(session.hook("SessionStart", "").stdout, b"");
    let context = session.prompt("t1").expect("the batch");
    assert_eq!(mails(&context), [("hello".to_owned(), false)]);
    assert!(!session.pending(), "offered in the open turn");
    session.seen(&context);
    session.stop("t1");
    assert!(!session.pending(), "acknowledged");
    assert_eq!(session.prompt("t2"), None);
    session.stop("t2");
    assert_eq!(queued(&session), Vec::<String>::new());
}

#[test]
fn an_interrupted_turn_gives_its_mail_again() {
    let session = attending();
    let first = session.prompt("t1").expect("the batch");
    session.seen(&first);
    assert_eq!(session.hook("Interrupt", "t1").stdout, b"");
    assert!(
        session.pending(),
        "the interrupted turn acknowledged nothing"
    );
    // A `Stop` of the interrupted turn, late, settles nothing.
    session.stop("t1");
    assert!(session.pending());
    let again = session.prompt("t2").expect("the batch again");
    assert_eq!(mails(&again), [("hello".to_owned(), true)]);
    session.seen(&again);
    session.stop("t2");
    assert!(!session.pending());
}

#[test]
fn a_turn_whose_mark_is_not_in_the_transcript_gives_its_mail_again() {
    let session = attending();
    session.prompt("t1").expect("the batch");
    session.seen("descant-batch:999:0123456789abcdef");
    session.stop("t1");
    assert!(session.pending());
    let again = session.prompt("t2").expect("the batch again");
    assert_eq!(mails(&again), [("hello".to_owned(), true)]);
}

#[test]
fn a_session_that_ends_leaves_its_mail_to_be_given_again() {
    let mut session = attending();
    session.prompt("t1").expect("the batch");
    assert_eq!(session.hook("SessionEnd", "t1").stdout, b"");
    assert!(session.pending());
    session.id = "the next session".into();
    let answer = session.call("team.attend", json!({"team": "lead-peer"}));
    assert_eq!(answer["result"]["attends"], "lead-peer", "{answer}");
    let again = session.prompt("u1").expect("the batch again");
    assert_eq!(mails(&again), [("hello".to_owned(), true)]);
}

#[test]
fn mail_sent_while_the_session_is_idle_queues_one_wake() {
    let session = idle();
    session.mail("2", "two");
    let runs = queued_runs(&session, 1);
    let wake = message(&session, &runs[0]);
    assert_eq!(reasons(&session), ["woken"]);
    // More mail before the wake's turn queues no second wake.
    session.mail("3", "three");
    queued_runs(&session, 1);

    let batch = wake_turn(&session, "w1", &wake).unwrap();
    assert_eq!(
        mails(&batch),
        [("two".to_owned(), false), ("three".to_owned(), false)]
    );
    session.seen(&batch);
    session.stop("w1");
    assert!(!session.pending());
    queued_runs(&session, 1);
}

#[test]
fn mail_sent_during_a_turn_with_none_wakes_the_session_at_its_end() {
    let session = idle();
    assert_eq!(session.prompt("t1"), None);
    session.mail("2", "during");
    assert_eq!(reasons(&session), ["after_turn"]);
    queued_runs(&session, 0);
    session.stop("t1");
    queued_runs(&session, 1);
}

/// An interrupted turn makes the session idle: its mail, given again, wakes it.
#[test]
fn an_interrupted_turns_mail_wakes_the_session() {
    let session = attending();
    session.prompt("t1").expect("the batch");
    session.hook("Interrupt", "t1");
    let runs = queued_runs(&session, 1);
    let batch = wake_turn(&session, "w1", &message(&session, &runs[0])).unwrap();
    assert_eq!(mails(&batch), [("hello".to_owned(), true)]);
}

/// Decision 8: the tenth wake is the last until the person's next prompt, and the view says
/// why.
#[test]
fn the_tenth_wake_in_a_row_is_the_last_until_the_persons_prompt() {
    let session = idle();
    for round in 1..=10 {
        woken_round(&session, round, round - 1);
    }
    session.mail("m11", "reply 11");
    queued_runs(&session, 10);
    assert_eq!(reasons(&session), ["not_woken_wakes"]);

    let batch = session.prompt("p1").unwrap();
    session.seen(&batch);
    session.stop("p1");
    woken_round(&session, 12, 10);
}

/// A `codex queue` that fails is run once: the view says the wake is unconfirmed, with its
/// message, until the session's next turn; the wake is counted, and the person's prompt after
/// it starts the count again.
#[test]
fn a_failing_codex_queue_is_run_once_and_the_view_says_so() {
    let session = idle();
    for round in 1..=9 {
        woken_round(&session, round, round - 1);
    }
    behave(&session, "fail");
    session.mail("m10", "reply 10");
    queued_runs(&session, 10);
    let view = waiting(&session);
    assert_eq!(view.len(), 1, "{view:?}");
    let (code, detail) = &view[0];
    assert_eq!(code, "woken_unconfirmed");
    assert!(
        detail.starts_with("woken, unconfirmed: `codex queue` failed (")
            && detail.contains("error: thread not found"),
        "{detail}"
    );
    session.mail("m10b", "more");
    queued_runs(&session, 10);

    // The person's prompt takes the mail, and starts the count again: ten more wakes.
    behave(&session, "");
    let batch = session.prompt("p1").unwrap();
    assert_eq!(mails(&batch).len(), 2);
    session.seen(&batch);
    session.stop("p1");
    for round in 11..=20 {
        woken_round(&session, round, round - 1);
    }
    session.mail("m21", "reply 21");
    queued_runs(&session, 20);
    assert_eq!(reasons(&session), ["not_woken_wakes"]);
}

#[test]
fn a_slow_codex_queue_is_run_once_and_the_view_says_so() {
    let session = idle();
    session
        .home
        .set_env("DESCANT_TEST_QUEUE_WITHIN_MS", Some("300"));
    session.home.ok(&["daemon", "stop"]);
    restart(&session);
    // Known again by a turn of the person's.
    assert_eq!(session.prompt("t1"), None);
    session.stop("t1");
    behave(&session, "slow");
    session.mail("2", "slow");
    queued_runs(&session, 1);
    let deadline = Instant::now() + Duration::from_secs(10);
    let detail = loop {
        let view = waiting(&session);
        if view[0].0 == "woken_unconfirmed" {
            break view[0].1.clone();
        }
        assert!(Instant::now() < deadline, "{view:?}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(detail.contains("no answer within 300 ms"), "{detail}");
    session.mail("3", "more");
    queued_runs(&session, 1);
    // The session's next turn shows the wake: the view says so no more.
    let batch = session.prompt("t2").unwrap();
    assert_eq!(mails(&batch).len(), 2);
}

/// The daemon killed just before or just after it runs `codex queue` queues no second wake:
/// the session is unknown when the daemon starts again.
#[test]
fn a_daemon_killed_around_codex_queue_queues_no_second_wake() {
    for (step, runs) in [("codex_queue", 0), ("codex_queue_ran", 1)] {
        let session = attending();
        session.home.set_env("DESCANT_CRASH_AFTER", Some(step));
        session.home.ok(&["daemon", "stop"]);
        restart(&session);
        let batch = session.prompt("t1").unwrap();
        session.seen(&batch);
        session.mail("2", "during");
        // The turn's end makes the session idle, with mail pending: the daemon notes the wake
        // and dies around the command.
        session.stop("t1");
        queued_runs(&session, runs);
        let deadline = Instant::now() + Duration::from_secs(10);
        while session.home.descant(&["daemon", "status"]).status.success() {
            assert!(Instant::now() < deadline, "{step}: the daemon still runs");
            std::thread::sleep(Duration::from_millis(50));
        }
        session.home.set_env("DESCANT_CRASH_AFTER", None);
        restart(&session);
        session.mail("3", "after");
        assert_eq!(reasons(&session), ["not_woken_unknown"; 2], "{step}");
        queued_runs(&session, runs);
        let batch = session.prompt("t2").unwrap();
        assert_eq!(mails(&batch).len(), 2, "{step}");
    }
}

/// The design's case: the daemon restarted during a live turn, then mail sent, gives no wake
/// before that turn's end, and the view says the session's state is unknown.
#[test]
fn a_daemon_restart_during_a_live_turn_gives_no_wake_before_its_end() {
    let session = idle();
    assert_eq!(session.prompt("t1"), None);
    session.home.ok(&["daemon", "stop"]);
    restart(&session);
    session.mail("2", "during the live turn");
    assert_eq!(reasons(&session), ["not_woken_unknown"]);
    queued_runs(&session, 0);
    session.stop("t1");
    let runs = queued_runs(&session, 1);
    let batch = wake_turn(&session, "w1", &message(&session, &runs[0])).unwrap();
    assert_eq!(mails(&batch), [("during the live turn".to_owned(), false)]);
}

/// A failed wake is counted: its turn, which Codex may still start, is not the person's, so the
/// limit holds after it.
#[test]
fn a_failed_wake_is_counted() {
    let session = idle();
    for round in 1..=9 {
        woken_round(&session, round, round - 1);
    }
    behave(&session, "fail");
    session.mail("m10", "reply 10");
    let runs = queued_runs(&session, 10);
    behave(&session, "");
    // Codex had queued it after all: its turn comes, holding its mark.
    let batch = wake_turn(&session, "w10", &message(&session, &runs[9])).unwrap();
    session.seen(&batch);
    session.stop("w10");
    session.mail("m11", "reply 11");
    queued_runs(&session, 10);
    assert_eq!(reasons(&session), ["not_woken_wakes"]);
}

/// A person's prompt between a wake and its turn starts the count again once: the wake's own
/// turn, coming after, does not.
#[test]
fn a_persons_prompt_between_a_wake_and_its_turn_resets_the_count_once() {
    let session = idle();
    for round in 1..=9 {
        woken_round(&session, round, round - 1);
    }
    session.mail("m10", "reply 10");
    let tenth = message(&session, &queued_runs(&session, 10)[9]);
    let batch = session.prompt("p1").unwrap();
    session.seen(&batch);
    session.stop("p1");
    woken_round(&session, 11, 10);
    // The tenth wake's own turn, late, holds its mark: it is not the person's.
    assert_eq!(wake_turn(&session, "w10", &tenth), None);
    session.stop("w10");
    for round in 12..=20 {
        woken_round(&session, round, round - 1);
    }
    // Ten since the person's prompt, rounds 11 to 20: no eleventh.
    session.mail("m21", "reply 21");
    queued_runs(&session, 20);
    assert_eq!(reasons(&session), ["not_woken_wakes"]);
}

#[test]
fn a_daemon_restart_leaves_the_open_turns_mail_to_be_given_again() {
    let session = attending();
    let context = session.prompt("t1").expect("the batch");
    session.home.ok(&["daemon", "stop"]);
    session.home.ok(&["daemon", "start"]);
    session.seen(&context);
    // Its `Stop` comes after the restart ended the turn: it settles nothing.
    session.stop("t1");
    assert!(session.pending());
    let again = session.prompt("t2").expect("the batch again");
    assert_eq!(mails(&again), [("hello".to_owned(), true)]);
}

/// A `codex queue` that exits but leaves a process holding its stderr open is reported within
/// the time allowed, and what it left is ended.
#[test]
fn a_codex_queue_that_leaves_a_process_behind_is_unconfirmed_in_time() {
    let session = idle();
    session
        .home
        .set_env("DESCANT_TEST_QUEUE_WITHIN_MS", Some("500"));
    session.home.ok(&["daemon", "stop"]);
    restart(&session);
    assert_eq!(session.prompt("t1"), None);
    session.stop("t1");
    behave(&session, "orphan");
    session.mail("2", "left behind");
    queued_runs(&session, 1);
    let deadline = Instant::now() + Duration::from_secs(5);
    while reasons(&session) != ["woken_unconfirmed"] {
        assert!(Instant::now() < deadline, "{:?}", waiting(&session));
        std::thread::sleep(Duration::from_millis(50));
    }
    let pid =
        std::fs::read_to_string(session.home.state.parent().unwrap().join("orphan.pid")).unwrap();
    let proc = PathBuf::from(format!("/proc/{}", pid.trim()));
    let deadline = Instant::now() + Duration::from_secs(5);
    // Ended and reaped by its parent shell's end, or left a zombie of init's: not running.
    while std::fs::read_to_string(proc.join("stat"))
        .is_ok_and(|stat| !stat.split(") ").nth(1).unwrap_or("").starts_with('Z'))
    {
        assert!(
            Instant::now() < deadline,
            "the process left behind still runs"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A session its server names first, as Codex's MCP server does with no `CODEX_HOME` set, is
/// woken under the same home its hooks name: Codex's default, `~/.codex`.
#[test]
fn a_session_its_server_named_first_is_woken_under_its_hooks_home() {
    let mut session = idle();
    let user = session.home.state.parent().unwrap().join("user");
    std::fs::create_dir(&user).unwrap();
    session.id = "019b0c1e-0000-7000-8000-000000000002".into();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_descant"));
    command
        .args(["mcp", "--attended", "--state-dir"])
        .arg(&session.home.state)
        .env_remove("DESCANT_STATE_DIR")
        .env_remove("CODEX_HOME")
        .env("HOME", &user)
        .env("PATH", session.home.session_path());
    let mut mcp = Mcp::spawn(command);
    mcp.meta = json!({"sessionId": session.id});
    let attended = mcp.call("attend", &json!({"team": "lead-peer"})).unwrap();
    assert_eq!(attended["attends"], "lead-peer", "{attended}");
    let hook = |event: &str, turn: &str| {
        let out = session
            .home
            .hook_with(CODEX, event, &session.input(event, turn), |command| {
                command
                    .env_remove("CODEX_HOME")
                    .env("HOME", &user)
                    .env("PATH", session.home.session_path());
            });
        assert!(out.status.success());
    };
    hook("UserPromptSubmit", "t1");
    hook("Stop", "t1");
    session.mail("2", "two");
    let runs = queued_runs(&session, 1);
    let (home, _) = runs[0].split_once('|').unwrap();
    assert_eq!(PathBuf::from(home), user.join(".codex"));
}
