//! The daemon as the Human meets it, through the `descant` binary (WP-004).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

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

    /// Runs `descant`, and fails the test if it has not exited within 30 seconds (a `daemon
    /// run` that should have refused would otherwise run on).
    fn descant(&self, args: &[&str]) -> Output {
        self.descant_in(Path::new("."), args)
    }

    /// [`Home::descant`] with `dir` as the working directory.
    fn descant_in(&self, dir: &Path, args: &[&str]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_descant"))
            .current_dir(dir)
            .args(args)
            .env("DESCANT_STATE_DIR", &self.state)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("descant {args:?} did not exit");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        child.wait_with_output().unwrap()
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
        let wider =
            said.contains("open to other users") || said.contains("not a private directory");
        assert!(wider, "{name}: {said}");
        assert!(said.contains("chmod go-rwx"), "{name}: {said}");
        chmod(&path, private);
    }
    // A socket left behind is removed at start, unless it is wider.
    let socket = home.state.join("daemon.sock");
    drop(UnixListener::bind(&socket).unwrap());
    chmod(&socket, 0o666);
    let said = home.refused(&["daemon", "run"]);
    assert!(
        said.contains("daemon.sock is not a private socket"),
        "{said}"
    );
    chmod(&socket, 0o600);
    home.ok(&["daemon", "start"]);
}

#[test]
fn the_client_sends_nothing_to_a_socket_others_could_have_placed() {
    let home = Home::new();
    std::fs::create_dir(&home.state).unwrap();
    chmod(&home.state, 0o755);
    std::fs::write(home.state.join("human.credential"), "secret\n").unwrap();
    let fake = UnixListener::bind(home.state.join("daemon.sock")).unwrap();
    fake.set_nonblocking(true).unwrap();
    let said = home.refused(&["daemon", "status"]);
    assert!(said.contains("refusing to talk to the daemon"), "{said}");
    assert!(fake.accept().is_err(), "the client connected");

    chmod(&home.state, 0o700);
    chmod(&home.state.join("daemon.sock"), 0o666);
    assert!(
        home.refused(&["daemon", "status"])
            .contains("not a private socket")
    );
    assert!(fake.accept().is_err(), "the client connected");
}

#[test]
fn a_stop_does_not_wait_for_the_caller_to_read_the_answer() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    let mut raw = home.raw();
    raw.hello(1);
    let stop = json!({"jsonrpc": "2.0", "id": 2, "method": "daemon.stop",
        "params": {"credential": home.credential()}});
    raw.writer
        .write_all(format!("{stop}\n").as_bytes())
        .unwrap();
    drop(raw);
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(home.state.join("daemon.sock")).is_ok() {
        assert!(Instant::now() < deadline, "the daemon did not stop");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn connections_past_the_bound_are_closed_and_the_daemon_still_serves() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    let mut open: Vec<Raw> = (0..128).map(|_| home.raw()).collect();
    // Each of those is served: it answers hello.
    assert!(open[127].hello(1).get("result").is_some());
    let mut past = home.raw();
    assert!(past.closed(), "a connection past the bound was served");
    open.clear();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !home.descant(&["daemon", "status"]).status.success() {
        assert!(Instant::now() < deadline, "the daemon did not recover");
        std::thread::sleep(Duration::from_millis(20));
    }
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

#[test]
fn the_client_sends_no_credential_to_a_daemon_of_another_version() {
    let home = Home::new();
    std::fs::create_dir(&home.state).unwrap();
    chmod(&home.state, 0o700);
    std::fs::write(home.state.join("human.credential"), "secret\n").unwrap();
    let fake = UnixListener::bind(home.state.join("daemon.sock")).unwrap();
    chmod(&home.state.join("daemon.sock"), 0o600);
    let server = std::thread::spawn(move || {
        let (stream, _) = fake.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        let mut hello = String::new();
        reader.read_line(&mut hello).unwrap();
        let answer = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 2, "daemon": "9"}});
        writer.write_all(format!("{answer}\n").as_bytes()).unwrap();
        let mut next = String::new();
        let _ = reader.read_line(&mut next);
        next
    });
    let said = home.refused(&["daemon", "status"]);
    assert!(said.contains("version_mismatch"), "{said}");
    let after_hello = server.join().unwrap();
    assert!(
        !after_hello.contains("secret"),
        "the credential was sent: {after_hello}"
    );
}

#[test]
fn start_writes_no_log_into_a_directory_others_can_reach() {
    let home = Home::new();
    std::fs::create_dir(&home.state).unwrap();
    chmod(&home.state, 0o755);
    let said = home.refused(&["daemon", "start"]);
    assert!(said.contains("not a private directory"), "{said}");
    assert!(!home.state.join("daemon.log").exists());

    chmod(&home.state, 0o700);
    let elsewhere = home.state.parent().unwrap().join("elsewhere");
    std::fs::write(&elsewhere, "").unwrap();
    std::os::unix::fs::symlink(&elsewhere, home.state.join("daemon.log")).unwrap();
    let said = home.refused(&["daemon", "start"]);
    assert!(said.contains("not a plain file"), "{said}");
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "");
}

#[test]
fn a_connection_that_never_says_hello_gives_its_slot_back() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    let mut silent = home.raw();
    silent
        .reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let began = Instant::now();
    assert!(silent.closed());
    assert!(began.elapsed() < Duration::from_secs(15));
}

#[test]
fn a_state_directory_under_a_directory_others_can_change_is_refused() {
    let home = Home::new();
    let shared = home.state.parent().unwrap().join("shared");
    std::fs::create_dir(&shared).unwrap();
    chmod(&shared, 0o777);
    let state = shared.join("state");
    let mut home = home;
    home.state = state;
    let run = |args: &[&str]| home.descant(args);
    let out = run(&["daemon", "run"]);
    assert!(!out.status.success(), "daemon run succeeded");
    assert!(
        stderr(&out).contains("can be changed by another user"),
        "{}",
        stderr(&out)
    );
    assert!(
        !home.state.exists(),
        "the daemon created the state directory first"
    );
    // A client checks too, once there is a socket to talk to.
    std::fs::create_dir(&home.state).unwrap();
    chmod(&home.state, 0o700);
    drop(UnixListener::bind(home.state.join("daemon.sock")).unwrap());
    chmod(&home.state.join("daemon.sock"), 0o600);
    let said = home.refused(&["daemon", "status"]);
    assert!(said.contains("can be changed by another user"), "{said}");
    std::fs::remove_file(home.state.join("daemon.sock")).unwrap();
    // Sticky, like /tmp: others cannot rename what is in it.
    chmod(&shared, 0o1777);
    let out = run(&["daemon", "start"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(run(&["daemon", "stop"]).status.success());
}

#[test]
fn a_link_or_a_relative_path_does_not_hide_a_directory_others_can_change() {
    let home = Home::new();
    let top = home.state.parent().unwrap().to_owned();
    let private = top.join("private");
    std::fs::create_dir(&private).unwrap();
    let open = top.join("open");
    std::fs::create_dir(&open).unwrap();
    chmod(&open, 0o777);
    // A link in a directory others can change, pointing at a private one.
    std::os::unix::fs::symlink(&private, open.join("link")).unwrap();

    let mut through_link = Home::new();
    through_link.state = open.join("link").join("state");
    let said = through_link.refused(&["daemon", "run"]);
    assert!(said.contains("can be changed by another user"), "{said}");
    let said = through_link.refused(&["daemon", "start"]);
    assert!(said.contains("can be changed by another user"), "{said}");
    // Nothing was made where the link points.
    assert!(!private.join("state").exists());

    let mut relative = Home::new();
    relative.state = PathBuf::from("state");
    let out = relative.descant_in(&open, &["daemon", "run"]);
    assert!(
        !out.status.success(),
        "a relative path under {open:?} was accepted"
    );
    assert!(
        stderr(&out).contains("can be changed by another user"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn lines_that_are_not_hello_do_not_extend_the_time_to_say_it() {
    let home = Home::new();
    home.ok(&["daemon", "start"]);
    let mut raw = home.raw();
    let began = Instant::now();
    let mut closed = false;
    while began.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_secs(1));
        let bad = raw.writer.write_all(b"{\"jsonrpc\": \"2.0\", \"id\": 1}\n");
        let mut answer = String::new();
        if bad.is_err() || raw.reader.read_line(&mut answer).map_or(true, |n| n == 0) {
            closed = true;
            break;
        }
    }
    assert!(closed, "the connection was kept past the hello deadline");
    assert!(began.elapsed() < Duration::from_secs(15));
}

#[test]
fn the_client_does_not_connect_where_the_state_directory_is_missing() {
    let home = Home::new();
    let said = home.refused(&["daemon", "status"]);
    assert!(said.contains("daemon_unreachable"), "{said}");
    assert!(!home.state.exists());
}

#[test]
fn a_start_right_after_a_stop_succeeds() {
    let home = Home::new();
    for _ in 0..5 {
        home.ok(&["daemon", "start"]);
        home.ok(&["daemon", "stop"]);
    }
    assert!(home.ok(&["daemon", "start"]).contains("is running"));
}
