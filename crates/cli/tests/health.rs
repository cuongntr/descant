//! `descant health` as the Human runs it (FEAT-002/WP-008, AC-004 for the daemon and teams): a
//! daemon that is down or speaks another protocol is a problem with its fix, and the command
//! fails; a running daemon with sound teams passes. A team whose score no longer checks is in
//! `crates/daemon/tests/health.rs`, which can write one into the store.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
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
    for expected in [
        "daemon: running, pid ",
        ", protocol 1, ok",
        "team lead-peer: score lead-peer, ok",
        "team mine: score advisor, ok",
        "agents: none supported yet",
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
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let other = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let hello: Value = serde_json::from_str(&line).unwrap();
        let refusal = json!({"jsonrpc": "2.0", "id": hello["id"], "error": {
            "code": -32000,
            "message": "this client speaks protocol 1 and the daemon 2",
            "data": {"refusal": "version_mismatch"}}});
        writeln!(&stream, "{refusal}").unwrap();
    });
    let (shown, passed) = health(&home);
    other.join().unwrap();
    assert!(!passed, "{shown}");
    assert!(
        shown.contains("broken: version_mismatch: this client speaks protocol 1 and the daemon 2")
            && shown.contains("then start it with this one, which speaks protocol 1"),
        "{shown}"
    );
}
