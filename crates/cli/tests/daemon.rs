//! The daemon as the Human meets it, through the `descant` binary (WP-004).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

struct Home {
    _dir: tempfile::TempDir,
    state: PathBuf,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        Self { _dir: dir, state }
    }

    fn descant(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_descant"))
            .args(args)
            .env("DESCANT_STATE_DIR", &self.state)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.descant(args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        String::from_utf8(out.stdout).unwrap()
    }

    fn refused(&self, args: &[&str]) -> String {
        let out = self.descant(args);
        assert!(!out.status.success(), "{args:?} succeeded");
        stderr(&out)
    }

    fn credential(&self) -> String {
        std::fs::read_to_string(self.state.join("human.credential"))
            .unwrap()
            .trim()
            .to_owned()
    }

    /// One raw connection, so a test can say what a real client would not.
    fn raw(&self) -> Raw {
        let stream = UnixStream::connect(self.state.join("daemon.sock")).unwrap();
        Raw {
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.descant(&["daemon", "stop"]);
    }
}

struct Raw {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Raw {
    fn send(&mut self, request: &Value) -> Value {
        self.line(&format!("{request}\n"))
    }

    fn line(&mut self, line: &str) -> Value {
        self.writer.write_all(line.as_bytes()).unwrap();
        let mut answer = String::new();
        self.reader.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap()
    }

    fn hello(&mut self, protocol: u32) -> Value {
        self.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "hello",
            "params": {"protocol": protocol, "client": "test"}}))
    }

    /// Whether the daemon closed the connection.
    fn closed(&mut self) -> bool {
        let mut rest = String::new();
        self.reader.read_line(&mut rest).unwrap() == 0
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn with_the_daemon_stopped_a_send_is_refused_as_unreachable() {
    let home = Home::new();
    let said = home.refused(&["send", "--to", "lead", "--client-id", "c1", "hello"]);
    assert!(said.contains("daemon_unreachable"), "{said}");
    assert!(said.contains("descant daemon start"), "{said}");
    // Nothing was started on the way, and nothing was written.
    assert!(!home.state.exists());

    home.ok(&["daemon", "start"]);
    home.ok(&["daemon", "stop"]);
    let said = home.refused(&["send", "--to", "lead", "--client-id", "c1", "hello"]);
    assert!(said.contains("daemon_unreachable"), "{said}");
    assert!(
        home.refused(&["daemon", "status"])
            .contains("daemon_unreachable")
    );
}

#[test]
fn start_and_stop_are_idempotent() {
    let home = Home::new();
    assert!(home.ok(&["daemon", "start"]).contains("is running"));
    assert!(home.ok(&["daemon", "start"]).contains("already running"));
    assert!(home.ok(&["daemon", "status"]).contains("teams: none"));
    assert!(home.ok(&["daemon", "stop"]).contains("stopped"));
    assert!(
        home.ok(&["daemon", "stop"])
            .contains("no daemon is running")
    );
}

#[test]
fn a_second_daemon_refuses_to_start() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    let said = home.refused(&["daemon", "run"]);
    assert!(said.contains("already running"), "{said}");
    // The first one still serves.
    home.ok(&["daemon", "status"]);
}

#[test]
fn wider_permissions_make_it_refuse_to_start() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    home.ok(&["daemon", "stop"]);
    for (name, private) in [
        ("", 0o700),
        ("descant.db", 0o600),
        ("human.credential", 0o600),
        ("daemon.lock", 0o600),
    ] {
        let path = home.state.join(name);
        chmod(&path, private | 0o044);
        let said = home.refused(&["daemon", "run"]);
        assert!(said.contains("open to other users"), "{name}: {said}");
        assert!(said.contains("chmod go-rwx"), "{name}: {said}");
        chmod(&path, private);
    }
    home.ok(&["daemon", "start"]);
}

#[test]
fn a_client_of_another_protocol_version_is_refused() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    let mut raw = home.raw();
    let answer = raw.hello(999);
    assert_eq!(answer["error"]["data"]["refusal"], "version_mismatch");
    assert!(raw.closed());
}

#[test]
fn a_call_needs_hello_first_and_a_registered_credential() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    let status = |credential: &str| {
        json!({"jsonrpc": "2.0", "id": 2, "method": "daemon.status",
            "params": {"credential": credential}})
    };

    let mut raw = home.raw();
    let answer = raw.send(&status(&home.credential()));
    assert_eq!(answer["error"]["code"], -32600, "{answer}");
    assert!(raw.closed());

    let mut raw = home.raw();
    assert!(raw.hello(1).get("result").is_some());
    let wrong = "0".repeat(64);
    let answer = raw.send(&status(&wrong));
    assert_eq!(
        answer["error"]["data"]["refusal"], "not_registered",
        "{answer}"
    );
    let answer = raw.send(&status(&home.credential()));
    assert!(answer["result"]["pid"].is_u64(), "{answer}");

    let stop = json!({"jsonrpc": "2.0", "id": 3, "method": "daemon.stop",
        "params": {"credential": wrong}});
    assert_eq!(
        raw.send(&stop)["error"]["data"]["refusal"],
        "not_registered"
    );
    assert_eq!(raw.line("not json\n")["error"]["code"], -32700);
    home.ok(&["daemon", "status"]);
}

#[test]
fn the_human_credential_is_in_no_argument_environment_or_log() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    let credential = home.credential();
    let log = std::fs::read_to_string(home.state.join("daemon.log")).unwrap();
    assert!(!log.contains(&credential));
    let pid = std::fs::read_to_string(home.state.join("daemon.lock")).unwrap();
    for what in ["cmdline", "environ"] {
        let seen = std::fs::read(format!("/proc/{}/{what}", pid.trim())).unwrap_or_default();
        assert!(
            !String::from_utf8_lossy(&seen).contains(&credential),
            "{what}"
        );
    }
}
