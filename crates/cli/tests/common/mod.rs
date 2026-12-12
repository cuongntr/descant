//! The `descant` binary as the Human runs it, in a state directory of its own.

#![allow(dead_code)]

pub mod mcp;
pub mod pty;
pub mod session;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub struct Home {
    _dir: tempfile::TempDir,
    /// More environment for every `descant` run from now on, and so for a daemon it starts,
    /// such as `DESCANT_CRASH_AFTER`.
    env: std::sync::Mutex<Vec<(String, String)>>,
    pub state: PathBuf,
    /// Found first on the daemon's `PATH`: a stand-in `claude` that gives a version when asked
    /// and otherwise reads its input and says nothing, so no test runs the real agent.
    pub bin: PathBuf,
}

impl Home {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let claude = bin.join("claude");
        // The shell stays, holding the worker's output open, as an agent waiting for mail does:
        // `exec cat >/dev/null` would close it, and the daemon would see the worker end.
        std::fs::write(&claude, "#!/bin/sh\n[ \"$1\" = --version ] && exec echo '2.1.337 (Claude Code)'\ncat >/dev/null\n").unwrap();
        chmod(&claude, 0o755);
        Self {
            _dir: dir,
            env: std::sync::Mutex::default(),
            state,
            bin,
        }
    }

    /// Sets `key` to `value` for every `descant` run from now on; `None` removes it.
    pub fn set_env(&self, key: &str, value: Option<&str>) {
        let mut env = self.env.lock().unwrap();
        env.retain(|(k, _)| k != key);
        if let Some(value) = value {
            env.push((key.to_owned(), value.to_owned()));
        }
    }

    /// The `PATH` every hook runs with: the session's, which finds first what is in
    /// `session-bin`, before the daemon's.
    pub fn session_path(&self) -> std::ffi::OsString {
        let mut path = self.session_bin().into_os_string();
        path.push(":");
        path.push(self.path());
        path
    }

    /// The `HOME` of every `descant` run: empty unless a test puts an agent's home there.
    pub fn user_home(&self) -> PathBuf {
        let home = self.state.parent().unwrap().join("user-home");
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    /// Found first on a session's `PATH` only, not the daemon's.
    pub fn session_bin(&self) -> PathBuf {
        self.state.parent().unwrap().join("session-bin")
    }

    /// The `CODEX_HOME` every hook runs under: a Codex session's.
    pub fn codex_home(&self) -> PathBuf {
        self.state.parent().unwrap().join("codex-home")
    }

    /// Runs `descant`, and fails the test if it has not exited within 30 seconds (a `daemon
    /// run` that should have refused would otherwise run on).
    pub fn descant(&self, args: &[&str]) -> Output {
        self.descant_in(Path::new("."), args)
    }

    /// [`Home::descant`] with `dir` as the working directory.
    pub fn descant_in(&self, dir: &Path, args: &[&str]) -> Output {
        self.descant_at(dir, self.state.as_os_str(), args)
    }

    /// [`Home::descant_in`] with `state` as `DESCANT_STATE_DIR`, which may be relative to `dir`.
    pub fn descant_at(&self, dir: &Path, state: &std::ffi::OsStr, args: &[&str]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_descant"))
            .current_dir(dir)
            .args(args)
            .env("DESCANT_STATE_DIR", state)
            .env("DESCANT_CONFIG_DIR", &self.bin)
            .env("PATH", self.path())
            // Never the Human's own agent homes: `health` reads them as setup does.
            .env("HOME", self.user_home())
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("PI_CODING_AGENT_DIR")
            .envs(self.env.lock().unwrap().clone())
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

    /// Runs `descant hook <agent> <event>` as the agent would, with `input` on its stdin, and
    /// gives its output; the test process is the session's process, as `claude` is a hook's
    /// parent.
    pub fn hook(&self, agent: &str, event: &str, input: &str) -> Output {
        self.hook_with(agent, event, input, |command| {
            command
                .env("CODEX_HOME", self.codex_home())
                .env("PATH", self.session_path());
        })
    }

    /// [`Home::hook`], with the environment `set` gives it instead of `CODEX_HOME`.
    pub fn hook_with(
        &self,
        agent: &str,
        event: &str,
        input: &str,
        set: impl FnOnce(&mut Command),
    ) -> Output {
        let state = self.state.display().to_string();
        let mut command = Command::new(env!("CARGO_BIN_EXE_descant"));
        command
            .args(["hook", agent, event, "--state-dir", &state])
            .env_remove("DESCANT_STATE_DIR");
        set(&mut command);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while child.try_wait().unwrap().is_none() {
            assert!(
                Instant::now() < deadline,
                "descant hook {event} did not exit"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        child.wait_with_output().unwrap()
    }

    pub fn path(&self) -> std::ffi::OsString {
        let mut path = self.bin.clone().into_os_string();
        if let Some(rest) = std::env::var_os("PATH") {
            path.push(":");
            path.push(rest);
        }
        path
    }

    pub fn ok(&self, args: &[&str]) -> String {
        let out = self.descant(args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        String::from_utf8(out.stdout).unwrap()
    }

    /// Runs `descant start` with `args` as the Human, and gives the started worker's id. The
    /// start names the worker's isolation level and, for `none`, what it does not prevent
    /// (AC-014).
    pub fn start(&self, args: &[&str]) -> u64 {
        let said = self.ok(&[&["start"], args].concat());
        let (first, rest) = said.split_once('\n').unwrap_or((&said, ""));
        let id = first
            .strip_prefix("participant ")
            .and_then(|rest| rest.strip_suffix(", isolation none"))
            .unwrap_or_else(|| panic!("not a start: {said}"));
        assert!(
            rest.contains(
                "isolation `none` prevents nothing: the worker can read and write \
                           anywhere you can"
            ),
            "{said}"
        );
        id.parse().unwrap()
    }

    pub fn refused(&self, args: &[&str]) -> String {
        let out = self.descant(args);
        assert!(!out.status.success(), "{args:?} succeeded");
        stderr(&out)
    }

    /// Puts `script` in place of the stand-in `claude`.
    pub fn claude(&self, script: &str) {
        let claude = self.bin.join("claude");
        std::fs::write(&claude, script).unwrap();
        chmod(&claude, 0o755);
    }

    pub fn credential(&self) -> String {
        std::fs::read_to_string(self.state.join("human.credential"))
            .unwrap()
            .trim()
            .to_owned()
    }

    /// One raw connection, so a test can say what a real client would not.
    pub fn raw(&self) -> Raw {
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

pub struct Raw {
    pub reader: BufReader<UnixStream>,
    pub writer: UnixStream,
}

impl Raw {
    pub fn send(&mut self, request: &Value) -> Value {
        self.line(&format!("{request}\n"))
    }

    pub fn line(&mut self, line: &str) -> Value {
        self.writer.write_all(line.as_bytes()).unwrap();
        let mut answer = String::new();
        self.reader.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap()
    }

    pub fn hello(&mut self, protocol: u32) -> Value {
        self.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "hello",
            "params": {"protocol": protocol, "client": "test"}}))
    }

    /// Whether the daemon closed the connection.
    pub fn closed(&mut self) -> bool {
        let mut rest = String::new();
        self.reader.read_line(&mut rest).unwrap() == 0
    }
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Starts `command`, again while its program is busy: a script a test has just written is busy
/// while another test's process, forked in between, still holds the file open for writing,
/// until that process execs.
pub fn spawn_written(command: &mut std::process::Command) -> std::process::Child {
    let mut tries = 0;
    loop {
        match command.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            spawned => return spawned.unwrap(),
        }
    }
}

pub fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}
