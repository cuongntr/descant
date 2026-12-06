//! A daemon for the tests of this crate: it runs in the test binary itself, started again with
//! the `daemon_helper` test selected, so a test can kill it like any process. Each test file
//! declares that test and calls [`run_if_helper`] from it.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use descant_protocol::StateDir;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// What the daemon keeps of `credential`.
pub fn hash(credential: &str) -> [u8; 32] {
    Sha256::digest(credential.as_bytes()).into()
}

const HELPER_ENV: &str = "DESCANT_TEST_DAEMON_STATE";

/// Runs the daemon when this binary was started by [`Daemon::start`]; does nothing otherwise.
pub fn run_if_helper() {
    if let Some(root) = std::env::var_os(HELPER_ENV) {
        descant_daemon::run(&StateDir::at(root)).unwrap();
    }
}

/// A daemon process; killed when dropped.
pub struct Daemon {
    pub child: Child,
    state: StateDir,
}

impl Daemon {
    /// Starts the daemon of `state` and waits until it answers on its socket.
    pub fn start(state: &StateDir) -> Self {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["daemon_helper", "--exact", "--test-threads=1"])
            .env(HELPER_ENV, state.root())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(state.socket()).is_err() {
            assert!(Instant::now() < deadline, "the daemon did not answer");
            std::thread::sleep(Duration::from_millis(20));
        }
        Self {
            child,
            state: StateDir::at(state.root()),
        }
    }

    /// A connection past `hello`.
    pub fn connect(&self) -> Connection {
        let stream = UnixStream::connect(self.state.socket()).unwrap();
        let mut connection = Connection {
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
        };
        let hello = connection.call("hello", &json!({"protocol": 1, "client": "test"}));
        assert!(hello.get("result").is_some(), "{hello}");
        connection
    }

    /// The Human's credential, which the daemon wrote at its first start.
    pub fn human_credential(&self) -> String {
        std::fs::read_to_string(self.state.human_credential())
            .unwrap()
            .trim()
            .to_owned()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One connection to the daemon, speaking JSON lines.
pub struct Connection {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Connection {
    /// Calls `method` with `params` and returns the whole response.
    pub fn call(&mut self, method: &str, params: &Value) -> Value {
        let line = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        self.writer
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
        let mut answer = String::new();
        self.reader.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap()
    }
}
