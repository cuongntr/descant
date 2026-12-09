//! `descant health` as the Human runs it (FEAT-002/WP-008, AC-004 for the daemon and teams): a
//! daemon that is down or speaks another protocol is a problem with its fix, and the command
//! fails; a running daemon with sound teams passes. A team whose score no longer checks is in
//! `crates/daemon/tests/health.rs`, which can write one into the store.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;

use serde_json::{Value, json};

mod common;

use common::{Home, stderr};

/// `descant health`'s output and whether it passed.
fn health(home: &Home) -> (String, bool) {
    let out = home.descant(&["health"]);
    let shown = String::from_utf8(out.stdout.clone()).unwrap();
    (format!("{shown}{}", stderr(&out)), out.status.success())
}

#[test]
fn a_stopped_daemon_fails_with_its_fix_and_is_not_started() {
    let home = Home::new();
    let (shown, passed) = health(&home);
    assert!(!passed, "{shown}");
    assert!(
        shown.contains("daemon: not answering, broken: daemon_unreachable")
            && shown.contains("fix: start it: `descant daemon start`")
            && shown.contains("1 problem found"),
        "{shown}"
    );
    assert!(!home.state.join("daemon.sock").exists());
}

#[test]
fn a_running_daemon_with_sound_teams_passes() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    home.ok(&["team", "found", "advisor", "--name", "mine"]);
    let (shown, passed) = health(&home);
    assert!(passed, "{shown}");
    let protocol = format!(", protocol {}, ok", descant_protocol::PROTOCOL_VERSION);
    for expected in [
        "daemon: running, pid ",
        &protocol,
        "team lead-peer: score lead-peer, ok",
        "team mine: score advisor, ok",
        "claude-code: 2.1.337, tested, ok",
    ] {
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
}

/// AC-003, the part a test must force: a worker whose session lists a sub-agent tool is named in
/// `health`, which fails with the fix. The real agent's tool list is checked in
/// `crates/daemon/tests/real_claude_code.rs`.
#[test]
fn a_worker_that_lists_a_sub_agent_tool_fails_health_with_its_fix() {
    let home = Home::new();
    // Lists `Agent` as its session starts, with its first input, as Claude Code does.
    home.claude(
        "#!/bin/sh\n[ \"$1\" = --version ] && exec echo '2.1.337 (Claude Code)'\nread -r line\n\
         echo '{\"type\":\"system\",\"subtype\":\"init\",\"claude_code_version\":\"2.1.337\",\
         \"tools\":[\"Bash\",\"Agent\"]}'\nexec cat >/dev/null\n",
    );
    home.ok(&["team", "found", "lead-peer"]);
    let id = home.start(&["peer"]);
    home.ok(&["send", "--to", "peer", "--client-id", "1", "hello"]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let (shown, passed) = loop {
        let (shown, passed) = health(&home);
        if !passed || std::time::Instant::now() > deadline {
            break (shown, passed);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(!passed, "{shown}");
    for expected in [
        "claude-code: 2.1.337, tested, broken: ",
        &format!("worker {id} listed the sub-agent tool(s) `Agent`"),
        "fix: the launch arguments no longer keep Claude Code's sub-agents out",
        "1 problem found",
    ] {
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
}

#[test]
fn a_daemon_speaking_another_protocol_fails_with_its_fix() {
    let home = Home::new();
    // A daemon of another Descant: it refuses this client's `hello` as a real one does.
    std::fs::create_dir_all(&home.state).unwrap();
    common::chmod(&home.state, 0o700);
    let socket = home.state.join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    common::chmod(&socket, 0o600);
    let other = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let hello: Value = serde_json::from_str(&line).unwrap();
        let refusal = json!({"jsonrpc": "2.0", "id": hello["id"], "error": {
            "code": -32000,
            "message": "this client speaks protocol 1 and the daemon 99",
            "data": {"refusal": "version_mismatch"}}});
        writeln!(&stream, "{refusal}").unwrap();
    });
    let (shown, passed) = health(&home);
    other.join().unwrap();
    assert!(!passed, "{shown}");
    assert!(
        shown.contains("broken: version_mismatch: this client speaks protocol 1 and the daemon 99")
            && shown.contains(&format!(
                "then start it with this one, which speaks protocol {}",
                descant_protocol::PROTOCOL_VERSION
            )),
        "{shown}"
    );
}

#[test]
fn a_credential_problem_gets_the_fix_that_suits_it() {
    let home = Home::new();
    home.ok(&["team", "found", "lead-peer"]);
    let file = home.state.join("human.credential");
    let kept = std::fs::read_to_string(&file).unwrap();
    let fails_with = |fix: &str| {
        let (shown, passed) = health(&home);
        assert!(!passed, "{shown}");
        assert!(shown.contains(fix), "{fix}: {shown}");
    };

    // Replaced while the daemon runs: the daemon holds the old one.
    std::fs::write(&file, "0".repeat(64)).unwrap();
    fails_with("is not the credential the daemon holds for the Human");
    // Unreadable.
    common::chmod(&file, 0o000);
    fails_with("readable by you alone: `chmod 600` it");
    // Missing.
    std::fs::remove_file(&file).unwrap();
    fails_with("the daemon writes the Human's credential when it starts without one");

    // Back as it was: sound again, and the daemon can be stopped.
    std::fs::write(&file, kept).unwrap();
    common::chmod(&file, 0o600);
    let (shown, passed) = health(&home);
    assert!(passed, "{shown}");
}
