//! A killed daemon starts again on what the store holds (WP-004).
//!
//! The daemon runs in this test binary, started again with `daemon_helper` selected, so the
//! test can kill it with SIGKILL like any process.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use descant_protocol::{
    Authenticated, Call, Credential, DaemonStatus, Hello, JsonRpc, NoArgs, Outcome,
    PROTOCOL_VERSION, Request, Response, StateDir,
};

const HELPER_ENV: &str = "DESCANT_TEST_DAEMON_STATE";

/// Not a test of its own: the daemon, when this binary is run by [`spawn`].
#[test]
fn daemon_helper() {
    if let Some(root) = std::env::var_os(HELPER_ENV) {
        descant_daemon::run(&StateDir::at(root)).unwrap();
    }
}

fn spawn(state: &StateDir) -> Child {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["daemon_helper", "--exact", "--test-threads=1"])
        .env(HELPER_ENV, state.root())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while hello(state).is_none() {
        assert!(Instant::now() < deadline, "the daemon did not answer");
        std::thread::sleep(Duration::from_millis(20));
    }
    child
}

type Connection = (BufReader<UnixStream>, UnixStream);

fn hello(state: &StateDir) -> Option<Connection> {
    let stream = UnixStream::connect(state.socket()).ok()?;
    let mut connection = (BufReader::new(stream.try_clone().unwrap()), stream);
    let hello = Call::Hello(Hello {
        protocol: PROTOCOL_VERSION,
        client: "test".into(),
    });
    matches!(call(&mut connection, hello).outcome, Outcome::Result(_)).then_some(connection)
}

fn call(connection: &mut Connection, call: Call) -> Response {
    let request = Request {
        jsonrpc: JsonRpc::V2,
        id: 1,
        call,
    };
    let mut line = serde_json::to_string(&request).unwrap();
    line.push('\n');
    connection.1.write_all(line.as_bytes()).unwrap();
    let mut answer = String::new();
    connection.0.read_line(&mut answer).unwrap();
    serde_json::from_str(&answer).unwrap()
}

fn status(state: &StateDir) -> DaemonStatus {
    let mut connection = hello(state).expect("the daemon answers");
    let credential = Credential::new(&std::fs::read_to_string(state.human_credential()).unwrap());
    let status = Call::DaemonStatus(Authenticated {
        credential: Some(credential),
        args: NoArgs {},
    });
    match call(&mut connection, status).outcome {
        Outcome::Result(value) => serde_json::from_value(value).unwrap(),
        Outcome::Error(e) => panic!("{e:?}"),
    }
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_killed_daemon_starts_again_on_what_the_store_holds() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));

    let mut first = spawn(&state);
    let credential = std::fs::read_to_string(state.human_credential()).unwrap();
    assert_eq!(mode(state.root()), 0o700);
    for file in [state.socket(), state.database(), state.human_credential()] {
        assert_eq!(mode(&file), 0o600, "{}", file.display());
    }
    first.kill().unwrap();
    first.wait().unwrap();
    // What the store holds: a team, written while no daemon runs.
    let mut store = descant_store::Store::open(&state.database()).unwrap();
    store.create_team("kept", "pair", "").unwrap();
    drop(store);

    // The killed daemon left its socket file; the lock it held went with it.
    assert!(state.socket().exists());
    let mut second = spawn(&state);
    let after = status(&state);
    assert_eq!(after.pid, second.id());
    let names: Vec<_> = after.teams.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["kept"]);
    assert_eq!(
        std::fs::read_to_string(state.human_credential()).unwrap(),
        credential,
        "the Human's credential is the same after a restart"
    );
    second.kill().unwrap();
    second.wait().unwrap();
}
