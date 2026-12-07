//! A daemon for the tests of this crate: it runs in the test binary itself, started again with
//! the `daemon_helper` test selected, so a test can kill it like any process. Each test file
//! declares that test and calls [`run_if_helper`] from it.
//!
//! The daemon finds a stand-in `claude` first on its `PATH`: the same test binary again, which
//! plays recorded Claude Code streams back (WP-010's transcripts) instead of running the agent
//! ([`stand_in`]). What each stand-in is given is kept beside the state directory, so a test can
//! read what a worker was sent.

#![allow(dead_code)]

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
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

/// The version a stand-in `claude` gives, when a test sets it in the daemon's environment.
pub const VERSION_ENV: &str = "DESCANT_TEST_CLAUDE_VERSION";

/// Set, to the stand-in's arguments, when this binary runs as a stand-in `claude`.
const STAND_IN_ENV: &str = "DESCANT_TEST_STAND_IN";

/// Runs the daemon when this binary was started by [`Daemon::start`], or a stand-in worker
/// when the daemon started it as `claude`; does nothing otherwise.
pub fn run_if_helper() {
    if let Ok(args) = std::env::var(STAND_IN_ENV) {
        stand_in::run(&args);
    }
    if std::env::var_os(NOT_DUMPABLE_ENV).is_some() {
        not_dumpable();
    }
    if let Some(root) = std::env::var_os(HELPER_ENV) {
        descant_daemon::run(&StateDir::at(root)).unwrap();
    }
}

/// Set when this binary runs as a process of the user that no one may read: [`not_dumpable`].
const NOT_DUMPABLE_ENV: &str = "DESCANT_TEST_NOT_DUMPABLE";

/// A process of this user whose environment cannot be read, as a browser's sandboxed process:
/// it makes itself not dumpable, then waits to be killed.
fn not_dumpable() -> ! {
    #[cfg(target_os = "linux")]
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable).unwrap();
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

/// Starts a process of this user whose environment cannot be read, and carries no tag.
pub fn start_not_dumpable() -> Child {
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "daemon_helper",
            "--exact",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(NOT_DUMPABLE_ENV, "1")
        .env_remove(HELPER_ENV)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // Until it has made itself so, its environment can be read.
    let environ = format!("/proc/{}/environ", child.id());
    eventually("the process to be not dumpable", || {
        std::fs::read(&environ).is_err()
    });
    child
}

/// The directory beside the state directory where the stand-in `claude` is, with the Human's
/// `config.toml`, and where each stand-in keeps what it was given.
pub fn beside(state: &StateDir) -> PathBuf {
    state.root().parent().unwrap().join("test")
}

/// Writes the Human's `config.toml`: for each `(role, plan)`, the stand-in plays `plan` for that
/// role's workers ([`stand_in`]); it is given as the role's model.
pub fn plan_roles(state: &StateDir, roles: &[(&str, &str)]) {
    let dir = beside(state);
    std::fs::create_dir_all(&dir).unwrap();
    let mut text = String::new();
    for (role, plan) in roles {
        let _ = writeln!(text, "[workers.roles.{role}]\nmodel = \"{plan}\"");
    }
    std::fs::write(dir.join("config.toml"), text).unwrap();
}

/// A daemon process; stopped as `SIGTERM` stops it when dropped, so its workers stop too.
pub struct Daemon {
    pub child: Child,
    state: StateDir,
}

impl Daemon {
    /// Starts the daemon of `state` and waits until it answers on its socket.
    pub fn start(state: &StateDir) -> Self {
        Self::start_with(state, &[])
    }

    /// [`Daemon::start`] with more environment, such as `DESCANT_CRASH_AFTER`.
    pub fn start_with(state: &StateDir, env: &[(&str, &str)]) -> Self {
        Self::launch(state, env, false)
    }

    /// A daemon that runs the real `claude` on the test's `PATH` as its workers, with `env` and
    /// none of the test's own `CLAUDE*` or `ANTHROPIC*` variables, such as those of a Claude Code
    /// session the tests are run from.
    pub fn start_real(state: &StateDir, env: &[(&str, &str)]) -> Self {
        Self::launch(state, env, true)
    }

    /// Runs the daemon of `state` with `env`, as [`Daemon::start_with`] does, when it is to
    /// refuse to start: waits until it has ended, and gives how it ended.
    pub fn refused(state: &StateDir, env: &[(&str, &str)]) -> std::process::ExitStatus {
        let test = beside(state);
        std::fs::create_dir_all(&test).unwrap();
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(test.join("daemon.log"))
            .unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "daemon_helper",
                "--exact",
                "--test-threads=1",
                "--nocapture",
            ])
            .current_dir(&test)
            .env(HELPER_ENV, state.root())
            .envs(env.iter().copied())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the daemon did not refuse to start");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn launch(state: &StateDir, env: &[(&str, &str)], real: bool) -> Self {
        let test = beside(state);
        std::fs::create_dir_all(test.join("given")).unwrap();
        let claude = test.join("claude");
        // Its version is the one Descant was tested with, or `DESCANT_TEST_CLAUDE_VERSION`.
        // Asked for its version, it gives the one Descant was tested with, or
        // `DESCANT_TEST_CLAUDE_VERSION`, and exits with `DESCANT_TEST_CLAUDE_VERSION_EXIT`; with
        // `DESCANT_TEST_CLAUDE_VERSION_HANG` it starts a child that holds its output, whose id it
        // writes to `given/version-hang.pid` (its own to `version-leader.pid`), and waits for it,
        // or with `leave` exits at once.
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then\n\
             if [ -n \"$DESCANT_TEST_CLAUDE_VERSION_HANG\" ]; then\n\
             echo $$ > '{given}/version-leader.pid'; sleep 600 & echo $! > '{given}/version-hang.pid'\n\
             [ \"$DESCANT_TEST_CLAUDE_VERSION_HANG\" = leave ] && exit 0; wait\nfi\n\
             echo \"${{{VERSION_ENV}:-{tested}}} (Claude Code)\"\n\
             exit \"${{DESCANT_TEST_CLAUDE_VERSION_EXIT:-0}}\"\nfi\n\
             exec env -u {HELPER_ENV} {STAND_IN_ENV}=\"$*\" '{exe}' daemon_helper --exact \
             --test-threads=1 --nocapture --quiet\n",
            given = test.join("given").display(),
            tested = descant_agents::claude_code::TESTED[0],
            exe = std::env::current_exe().unwrap().display()
        );
        std::fs::write(&claude, script).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut path = std::env::var("PATH").unwrap_or_default();
        if !real {
            path = format!("{}:{path}", test.display());
        }
        // What the daemon and its workers report, for a test that fails.
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(test.join("daemon.log"))
            .unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        if real {
            // As if started from a Claude Code session, with made-up values: the daemon keeps
            // them from its workers.
            command
                .env_clear()
                .envs(
                    std::env::vars()
                        .filter(|(k, _)| !k.starts_with("CLAUDE") && !k.starts_with("ANTHROPIC")),
                )
                .envs([
                    ("CLAUDECODE", "1"),
                    ("CLAUDE_CODE_ENTRYPOINT", "cli"),
                    ("CLAUDE_CODE_SESSION_ID", "not-a-session"),
                    ("CLAUDE_CODE_MESSAGING_TOKEN", "not-a-token"),
                ]);
        }
        // Its own directory, from which a relative entry of its `PATH` counts.
        command.current_dir(&test);
        let child = command
            .args([
                "daemon_helper",
                "--exact",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(HELPER_ENV, state.root())
            .env("PATH", path)
            .env("DESCANT_CONFIG_DIR", &test)
            .envs(env.iter().copied())
            .stdout(Stdio::null())
            .stderr(log)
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

impl Daemon {
    /// Kills the daemon with `SIGKILL`, leaving its workers running.
    pub fn kill(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Waits for the daemon to end by itself, as it does at a crash point.
    pub fn wait_crashed(mut self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the daemon did not crash");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_some() {
            return;
        }
        let _ = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status();
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.child.try_wait().ok().flatten().is_none() {
            if Instant::now() > deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Waits up to 20 seconds for `ready`, polling.
pub fn eventually(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A stand-in `claude` for the daemon to run as a worker.
///
/// It plays a plan, given as the model (`--model`, from [`plan_roles`]): fixture names of WP-010's
/// recorded Claude Code streams separated by commas, the n-th played for the n-th batch it reads
/// (the last again for any later one), each `result_index` set to that batch's index as
/// Claude Code counts them. `process-ended` ends the process after its lines. A fixture name may
/// carry a change to its `result` line: `+failed` reports the turn failed (`is_error`, an error
/// subtype), `+stale` names a turn that is not the open one (its index plus 1000), and
/// `+sub-agents` adds Claude Code's sub-agent tool `Agent` to the session's tools; `~held` waits,
/// before the `result` line, for the test to [`release`] it; `late-` before the name first
/// repeats the previous batch's completed `result`, as a duplicate that arrives once the next
/// turn is open. More steps are no recording: `interrupted-during-output` is assembled from
/// recorded lines (the start and answer text of `completed`, then the `result` of
/// `interrupted-before-output`, whose `terminal_reason` is `aborted_streaming`);
/// `leave-child` starts a child that keeps the output open and ends the process; `flood` writes
/// lines without pause. Three plans are no streams: `mute` never reads
/// its input, `stall` reads the first 4 KiB of it, says so (`.stalled`), and reads no more, and
/// `silent` reads it and says nothing. With no model it plays `completed`. A
/// stand-in whose input ends stays until it is killed.
///
/// Each stand-in writes, under [`beside`]`/given/<participant>`, its arguments, directory and
/// process id (`.start`), the names of its `CLAUDE*` variables (`.env`), each line it reads
/// (`.jsonl`), and the process id of a child it leaves (`.child`).
pub mod stand_in {
    use std::io::{BufRead, Write};
    use std::path::Path;

    const TRANSCRIPTS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../agents/tests/transcripts/claude-code"
    );

    /// Reads no more of its input: after its first 4 KiB, saying so in `stalled`, when `stall`.
    fn stop_reading(stall: bool, stalled: &Path) -> ! {
        if stall {
            let mut first = [0u8; 4096];
            std::io::Read::read_exact(&mut std::io::stdin().lock(), &mut first).unwrap();
            std::fs::write(stalled, "").unwrap();
        }
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }

    /// The lines of a recorded fixture, or of `interrupted-during-output`, assembled from them.
    fn fixture_lines(fixture: &str) -> Vec<String> {
        let read = |name: &str| {
            std::fs::read_to_string(format!("{TRANSCRIPTS}/{name}.jsonl"))
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect::<Vec<String>>()
        };
        if fixture == "interrupted-during-output" {
            let mut lines: Vec<String> = read("completed").into_iter().take(2).collect();
            lines.push(read("interrupted-before-output")[3].clone());
            lines
        } else {
            read(fixture)
        }
    }

    pub fn run(args: &str) -> ! {
        let words: Vec<&str> = args.split(' ').collect();
        let plan = words
            .iter()
            .position(|w| *w == "--model")
            .map_or("completed", |i| words[i + 1]);
        // `<scope>-<participant id>`.
        let tag = std::env::var(descant_supervisor::WORKER_ENV).unwrap();
        let tag = tag.rsplit('-').next().unwrap();
        let config = std::env::var("DESCANT_CONFIG_DIR").unwrap();
        let given = Path::new(&config).join("given");
        let here = std::env::current_dir().unwrap();
        std::fs::write(
            given.join(format!("{tag}.start")),
            format!("{}\n{}\n{args}\n", std::process::id(), here.display()),
        )
        .unwrap();
        // The names of its `CLAUDE*` variables.
        let mut names: Vec<String> = std::env::vars()
            .map(|(name, _)| name)
            .filter(|name| name.starts_with("CLAUDE"))
            .collect();
        names.sort();
        std::fs::write(given.join(format!("{tag}.env")), names.join("\n")).unwrap();
        if plan == "mute" || plan == "stall" {
            stop_reading(plan == "stall", &given.join(format!("{tag}.stalled")));
        }
        let steps: Vec<&str> = plan.split(',').collect();
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(given.join(format!("{tag}.jsonl")))
            .unwrap();
        let mut out = std::io::stdout().lock();
        for (index, line) in std::io::stdin().lock().lines().enumerate() {
            let line = line.unwrap();
            writeln!(log, "{line}").unwrap();
            if plan == "silent" {
                continue;
            }
            let step = steps[index.min(steps.len() - 1)];
            if step == "leave-child" {
                let child = std::process::Command::new("sleep")
                    .arg("3600")
                    .spawn()
                    .unwrap();
                std::fs::write(given.join(format!("{tag}.child")), child.id().to_string()).unwrap();
                std::process::exit(0);
            }
            if step == "flood" {
                loop {
                    let _ = writeln!(out, "{{\"type\":\"flood\"}}");
                }
            }
            let (step, held) = step
                .strip_suffix("~held")
                .map_or((step, false), |step| (step, true));
            let (step, late) = step
                .strip_prefix("late-")
                .map_or((step, false), |step| (step, true));
            let (fixture, change) = step.split_once('+').unwrap_or((step, ""));
            let lines = fixture_lines(fixture);
            if late {
                let previous = fixture_lines("completed")[3].replace(
                    "\"result_index\":0",
                    &format!("\"result_index\":{}", index.saturating_sub(1)),
                );
                writeln!(out, "{previous}").unwrap();
                out.flush().unwrap();
            }
            for event in &lines {
                let mut event: serde_json::Value = serde_json::from_str(event).unwrap();
                if event["subtype"] == "init" && change == "sub-agents" {
                    event["tools"].as_array_mut().unwrap().push("Agent".into());
                }
                if event.get("result_index").is_some() {
                    if held {
                        out.flush().unwrap();
                        let go = given.join(format!("{tag}.go{index}"));
                        while !go.exists() {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                    }
                    event["result_index"] = index.into();
                    match change {
                        "failed" => {
                            event["is_error"] = true.into();
                            event["subtype"] = "error_during_execution".into();
                        }
                        "stale" => event["result_index"] = (index + 1000).into(),
                        _ => {}
                    }
                }
                writeln!(out, "{event}").unwrap();
            }
            out.flush().unwrap();
            if step == "process-ended" {
                std::process::exit(0);
            }
        }
        // Its input closed: it stays, as an agent's leftover child would, until it is killed.
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }
}

/// Lets the stand-in of worker `participant` write the `result` of its batch `index`, held by
/// `~held`.
pub fn release(state: &StateDir, participant: u64, index: usize) {
    std::fs::write(
        beside(state).join(format!("given/{participant}.go{index}")),
        "",
    )
    .unwrap();
}

/// What the stand-in of worker `participant` was given: each batch, as the JSON message
/// Claude Code reads.
pub fn given(state: &StateDir, participant: u64) -> Vec<Value> {
    let path = beside(state).join(format!("given/{participant}.jsonl"));
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The stand-in of worker `participant` as it last started: its process id, directory and
/// arguments.
pub fn started(state: &StateDir, participant: u64) -> Option<(u32, PathBuf, String)> {
    let text =
        std::fs::read_to_string(beside(state).join(format!("given/{participant}.start"))).ok()?;
    let mut lines = text.lines();
    Some((
        lines.next()?.parse().ok()?,
        PathBuf::from(lines.next()?),
        lines.next()?.to_owned(),
    ))
}

/// Whether process `pid` still exists. Once the daemon that started it is gone its parent
/// reaps it, so a process killed with its daemon is not left a zombie for long.
pub fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// One connection to the daemon, speaking JSON lines.
pub struct Connection {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Connection {
    /// Calls `method` with `params` and returns the whole response.
    pub fn call(&mut self, method: &str, params: &Value) -> Value {
        self.try_call(method, params)
            .unwrap_or_else(|| panic!("the daemon closed the connection before answering {method}"))
    }

    /// [`Connection::call`], or `None` when the daemon ended before answering.
    pub fn try_call(&mut self, method: &str, params: &Value) -> Option<Value> {
        let line = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        self.writer.write_all(format!("{line}\n").as_bytes()).ok()?;
        let mut answer = String::new();
        match self.reader.read_line(&mut answer) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(serde_json::from_str(&answer).unwrap()),
        }
    }
}
