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
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use descant_protocol::StateDir;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Founds team `name` from the shipped score `score` straight in the store, with the cards a
/// founding client sends, as the daemon would keep them.
pub fn found_shipped(
    db: &mut descant_store::Store,
    name: &str,
    score: &str,
    founder: &str,
) -> (
    descant_domain::ids::TeamId,
    descant_domain::ids::ParticipantId,
) {
    let text = descant_score::shipped(score).unwrap();
    let prompts = shipped_prompts(score).to_string();
    db.found_team_with_prompts(name, score, text, Some(&prompts), founder, "/")
        .unwrap()
}

/// The prompts of the shipped score `score`, as `team.found` carries them.
pub fn shipped_prompts(score: &str) -> Value {
    let prompts: serde_json::Map<String, Value> = descant_score::shipped_prompts(score)
        .into_iter()
        .map(|(path, text)| (path, Value::String(text.unwrap())))
        .collect();
    Value::Object(prompts)
}

/// What the daemon keeps of `credential`.
pub fn hash(credential: &str) -> [u8; 32] {
    Sha256::digest(credential.as_bytes()).into()
}

const HELPER_ENV: &str = "DESCANT_TEST_DAEMON_STATE";

/// The version a stand-in `claude` gives, when a test sets it in the daemon's environment.
pub const VERSION_ENV: &str = "DESCANT_TEST_CLAUDE_VERSION";

/// Set, to the stand-in's arguments, when this binary runs as a stand-in `claude`.
const STAND_IN_ENV: &str = "DESCANT_TEST_STAND_IN";

/// Set when the stand-in is `codex` rather than `claude`.
const STAND_IN_CODEX_ENV: &str = "DESCANT_TEST_STAND_IN_CODEX";

/// The version a stand-in `codex` gives, when a test sets it in the daemon's environment.
pub const CODEX_VERSION_ENV: &str = "DESCANT_TEST_CODEX_VERSION";

/// Set when the stand-in is `pi`.
const STAND_IN_PI_ENV: &str = "DESCANT_TEST_STAND_IN_PI";

/// The version a stand-in `pi` gives, when a test sets it in the daemon's environment.
pub const PI_VERSION_ENV: &str = "DESCANT_TEST_PI_VERSION";

/// Runs the daemon when this binary was started by [`Daemon::start`], or a stand-in worker
/// when the daemon started it as `claude`; does nothing otherwise.
pub fn run_if_helper() {
    if let Ok(args) = std::env::var(STAND_IN_ENV) {
        if std::env::var_os(STAND_IN_CODEX_ENV).is_some() {
            stand_in_codex::run(&args);
        }
        if std::env::var_os(STAND_IN_PI_ENV).is_some() {
            stand_in_pi::run(&args);
        }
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
/// role's workers ([`stand_in`]); it is given as the role's model. A plan `codex:<plan>` sets
/// the role's agent to Codex, whose stand-in plays `<plan>` ([`stand_in_codex`]); `pi:<plan>`
/// to pi ([`stand_in_pi`]).
pub fn plan_roles(state: &StateDir, roles: &[(&str, &str)]) {
    let dir = beside(state);
    std::fs::create_dir_all(&dir).unwrap();
    let mut text = String::new();
    for (role, plan) in roles {
        let _ = writeln!(text, "[workers.roles.{role}]");
        // `<agent>:<plan>` names the agent; a plan alone is for Claude Code.
        let plan = match plan.split_once(':') {
            Some((agent @ ("codex" | "pi"), plan)) => {
                let _ = writeln!(text, "agent = \"{agent}\"");
                plan
            }
            _ => plan,
        };
        let _ = writeln!(text, "model = \"{plan}\"");
    }
    std::fs::write(dir.join("config.toml"), text).unwrap();
}

/// The Human's Codex home the daemon of the tests is given (`CODEX_HOME`), beside the state
/// directory: never the real one.
pub fn codex_home(state: &StateDir) -> PathBuf {
    beside(state).join("codex-home")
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
        // The stand-in `codex`: asked for its version, it gives the one Descant was tested with,
        // or `DESCANT_TEST_CODEX_VERSION`.
        let codex = test.join("codex");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then\n\
             echo \"codex-cli ${{{CODEX_VERSION_ENV}:-{tested}}}\"; exit 0\nfi\n\
             exec env -u {HELPER_ENV} {STAND_IN_ENV}=\"$*\" {STAND_IN_CODEX_ENV}=1 '{exe}' \
             daemon_helper --exact --test-threads=1 --nocapture --quiet\n",
            tested = descant_agents::codex::TESTED[0],
            exe = std::env::current_exe().unwrap().display()
        );
        std::fs::write(&codex, script).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The stand-in `pi`: asked for its version, it gives the one Descant was tested with, or
        // `DESCANT_TEST_PI_VERSION`.
        let pi = test.join("pi");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then\n\
             echo \"${{{PI_VERSION_ENV}:-{tested}}}\"; exit 0\nfi\n\
             exec env -u {HELPER_ENV} {STAND_IN_ENV}=\"$*\" {STAND_IN_PI_ENV}=1 '{exe}' \
             daemon_helper --exact --test-threads=1 --nocapture --quiet\n",
            tested = descant_agents::pi::TESTED[0],
            exe = std::env::current_exe().unwrap().display()
        );
        std::fs::write(&pi, script).unwrap();
        std::fs::set_permissions(&pi, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir_all(codex_home(state)).unwrap();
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
            // Never the Human's own Codex home, but for the real agent.
            .envs((!real).then(|| ("CODEX_HOME", codex_home(state))))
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
        connect_to(&self.state)
    }
}

/// A connection to the daemon of `state`, however it was started, after its hello.
pub fn connect_to(state: &StateDir) -> Connection {
    let stream = UnixStream::connect(state.socket()).unwrap();
    let mut connection = Connection {
        reader: BufReader::new(stream.try_clone().unwrap()),
        writer: stream,
    };
    let hello = connection.call(
        "hello",
        &json!({"protocol": descant_protocol::PROTOCOL_VERSION, "client": "test"}),
    );
    assert!(hello.get("result").is_some(), "{hello}");
    connection
}

impl Daemon {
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
    pub(super) fn stop_reading(stall: bool, stalled: &Path) -> ! {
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

/// A stand-in `codex` for the daemon to run as a worker: it speaks the app server's JSON-RPC
/// as Codex 0.163.0 did in WP-012's recordings, playing them back line by line. An answer is
/// written only once the request it answers was read, and after a request of its own it waits
/// for the answer, so the order on both sides is the recorded one.
///
/// Its plan is the thread's model (`thread/start`'s `model`, from [`plan_roles`]'s `codex:`):
/// steps separated by commas, the n-th played for the n-th `turn/start` (the last again for any
/// later one). The session starts as in the `completed` recording, unless the plan starts with a
/// start step: `start-agents` reports sub-agents enabled, `start-server` reports a server of the
/// Human's running with a tool, `start-refused` answers `thread/start` with an error, and
/// `stall`, once its session started, takes the first bytes of the next write, says so
/// (`.stalled`), and reads no more. A turn step is a recording's name, its turn played on this
/// session's thread with a turn id of its own (`turn-<n>`), with changes: `+failed` reports the
/// turn failed, `+usage-limit` reports it failed at the account's usage limit, as Codex names
/// it, `+stale` names a turn that is not the open one, `~held` waits, before
/// `turn/completed`, for the test to [`release`] it, and `late-` before the name repeats the
/// previous turn's completion once the new turn is bound. More steps are no recording: `open`
/// binds the turn and says nothing more, `no-turn-id` answers `turn/start` without an id,
/// `sub-agent` starts a sub-agent item in the turn, `early-ends~held` waits for the test, then
/// writes the turn's completion and a completion that names no turn before it answers
/// `turn/start`, and `leave-child` starts a child that keeps the output open and ends the
/// process. Two are assembled from recorded lines: `interrupted-before-output` (the start of the
/// `interrupted` turn, then its end) and `interrupted-in-tool` (the `command-allow` turn up to
/// its command's start, then the `interrupted` end). `process-ended` ends the process after its lines. A
/// stand-in whose input ends stays until it is killed.
///
/// It writes under [`beside`]`/given/<participant>` its arguments, directory and process id
/// (`.start`), each line it reads (`.jsonl`) and the id of a child it leaves (`.child`).
pub mod stand_in_codex {
    use std::io::{BufRead, Write};
    use std::path::{Path, PathBuf};

    use serde_json::{Value, json};

    const TRANSCRIPTS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../agents/tests/transcripts/codex"
    );

    /// The requests the session makes first, by the id it gives them.
    const FIRST_REQUESTS: [&str; 5] = [
        "",
        "initialize",
        "thread/start",
        "config/read",
        "mcpServerStatus/list",
    ];

    fn recorded(name: &str) -> Vec<Value> {
        std::fs::read_to_string(format!("{TRANSCRIPTS}/{name}.jsonl"))
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// The recorded first turn: from the answer to `turn/start` (id 5) to its `turn/completed`.
    fn turn_of(lines: &[Value]) -> Vec<Value> {
        let mut turn: Vec<Value> = Vec::new();
        for message in lines.iter().skip_while(|m| m["id"] != 5) {
            turn.push(message.clone());
            if message["method"] == "turn/completed" {
                break;
            }
        }
        turn
    }

    /// The value of the launch setting `key` in the stand-in's arguments, as written.
    fn setting<'a>(args: &'a str, key: &str) -> &'a str {
        args.split(" -c ")
            .find_map(|setting| setting.strip_prefix(&format!("{key}=")))
            .unwrap_or_else(|| panic!("no {key} in {args}"))
    }

    /// The recording's paths of Descant's server, as this worker was launched with them, so that
    /// `config/read` reports the server as launched.
    fn as_launched(message: &Value, args: &str) -> Value {
        let program: String =
            serde_json::from_str(setting(args, "mcp_servers.descant.command")).unwrap();
        let tool_args: Vec<String> =
            serde_json::from_str(setting(args, "mcp_servers.descant.args")).unwrap();
        let env = setting(args, "mcp_servers.descant.env");
        let state = &env[env.find('"').unwrap() + 1..env.rfind('"').unwrap()];
        // The recordings predate a worker's `--tools`: their arguments are replaced whole.
        let recorded = r#"["mcp","--credential-file","/work/state/workers/7.credential"]"#;
        let text = message
            .to_string()
            .replace(recorded, &serde_json::to_string(&tool_args).unwrap())
            .replace("/work/state/workers/7.credential", &tool_args[2])
            .replace("/work/bin/descant", &program)
            .replace("/work/state", state);
        serde_json::from_str(&text).unwrap()
    }

    /// Turn `name` of its recording, on `thread` as turn `own`, without what answers a request
    /// the recorder alone made (an interrupt, id 1000 and up).
    fn own_turn(name: &str, thread: &str, own: &str) -> Vec<Value> {
        let lines = recorded(name);
        let recorded_thread = lines[1]["result"]["thread"]["id"].as_str().unwrap();
        let turn = turn_of(&lines);
        let recorded_turn = turn[0]["result"]["turn"]["id"].as_str().unwrap();
        turn.iter()
            .filter(|m| m["id"].as_u64().is_none_or(|id| id < 1000))
            .map(|m| {
                let text = m
                    .to_string()
                    .replace(recorded_thread, thread)
                    .replace(recorded_turn, own);
                serde_json::from_str(&text).unwrap()
            })
            .collect()
    }

    /// The turn a step plays: a recording's, or one assembled from recorded lines.
    fn assembled(fixture: &str, thread: &str, own: &str) -> Vec<Value> {
        // Up to the first item of `kind` started, then the recorded interrupted end.
        let cut = |name: &str, kind: &str, keep: bool| {
            let mut lines = own_turn(name, thread, own);
            let at = lines
                .iter()
                .position(|m| m["method"] == "item/started" && m["params"]["item"]["type"] == kind)
                .unwrap();
            lines.truncate(if keep { at + 1 } else { at });
            let interrupted = own_turn("interrupted", thread, own);
            lines.extend_from_slice(&interrupted[interrupted.len() - 2..]);
            lines
        };
        match fixture {
            "interrupted-before-output" => cut("interrupted", "agentMessage", false),
            "interrupted-in-tool" => cut("command-allow", "commandExecution", true),
            _ => own_turn(fixture, thread, own),
        }
    }

    fn wait_forever() -> ! {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }

    /// The other side of the conversation: what the daemon writes, read line by line and kept.
    struct Peer {
        input: std::io::StdinLock<'static>,
        log: std::fs::File,
        out: std::io::StdoutLock<'static>,
        given: PathBuf,
        tag: String,
    }

    impl Peer {
        /// Waits for the test to [`release`] turn `index`.
        fn wait_for(&self, index: usize) {
            let go = self.file(&format!(".go{index}"));
            while !go.exists() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        /// The next message the daemon writes; when its input ends, it stays until killed, as
        /// an agent's leftover child would.
        fn next(&mut self) -> Value {
            let mut line = String::new();
            if self.input.read_line(&mut line).unwrap_or(0) == 0 {
                wait_forever();
            }
            write!(self.log, "{line}").unwrap();
            serde_json::from_str(&line).unwrap()
        }

        /// Reads until the request `method`, with `id` if given, and gives it.
        fn request(&mut self, method: &str, id: Option<u64>) -> Value {
            loop {
                let message = self.next();
                if message["method"] == method && id.is_none_or(|id| message["id"] == id) {
                    return message;
                }
            }
        }

        fn say(&mut self, message: &Value) {
            writeln!(self.out, "{message}").unwrap();
            self.out.flush().unwrap();
        }

        /// Plays one recorded message: an answer to one of the session's first requests once
        /// that request is read; a request of its own, then the wait for its answer; anything
        /// else at once.
        fn play(&mut self, message: &Value) {
            let is_request = message.get("method").is_some() && message.get("id").is_some();
            let is_answer = message.get("method").is_none() && message.get("id").is_some();
            if is_answer && let Some(id) = message["id"].as_u64().filter(|id| *id < 5) {
                self.request(FIRST_REQUESTS[usize::try_from(id).unwrap()], Some(id));
            }
            self.say(message);
            if is_request {
                loop {
                    let answer = self.next();
                    if answer.get("method").is_none() && answer["id"] == message["id"] {
                        break;
                    }
                }
            }
        }

        fn file(&self, suffix: &str) -> PathBuf {
            self.given.join(format!("{}{suffix}", self.tag))
        }
    }

    pub fn run(args: &str) -> ! {
        let tag = std::env::var(descant_supervisor::WORKER_ENV).unwrap();
        let tag = tag.rsplit('-').next().unwrap().to_owned();
        let config = std::env::var("DESCANT_CONFIG_DIR").unwrap();
        let given = Path::new(&config).join("given");
        let here = std::env::current_dir().unwrap();
        std::fs::write(
            given.join(format!("{tag}.start")),
            format!("{}\n{}\n{args}\n", std::process::id(), here.display()),
        )
        .unwrap();
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(given.join(format!("{tag}.jsonl")))
            .unwrap();
        let mut peer = Peer {
            input: std::io::stdin().lock(),
            log,
            out: std::io::stdout().lock(),
            given,
            tag,
        };
        let (thread, steps) = begin(&mut peer, args);
        let mut previous: Option<String> = None;
        let mut index = 0;
        loop {
            let step = steps[index.min(steps.len() - 1)];
            previous = Some(turn(&mut peer, &thread, index, step, previous.as_deref()));
            index += 1;
        }
    }

    /// Plays the start of the session, changed as the plan's start step says; the thread's id
    /// and the plan's turn steps.
    fn begin(peer: &mut Peer, args: &str) -> (String, Vec<&'static str>) {
        let mut start: Vec<Value> = recorded("completed")
            .into_iter()
            .take_while(|m| m["id"] != 5)
            .collect();
        let thread = start[1]["result"]["thread"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        // `thread/start` carries the plan: it is read before its answer is given.
        peer.play(&start.remove(0));
        let asked = peer.request("thread/start", Some(2));
        let plan: &'static str = asked["params"]["model"]
            .as_str()
            .unwrap_or("completed")
            .to_owned()
            .leak();
        let mut steps: Vec<&'static str> = plan.split(',').collect();
        let first = steps[0];
        if first.starts_with("start-") || first == "stall" {
            steps.remove(0);
        }
        if first == "start-refused" {
            peer.say(&json!({"id": 2, "error": {"code": -32600, "message": "no such model"}}));
            wait_forever();
        }
        for mut message in start {
            if message["id"] == 2 {
                peer.say(&message);
                continue;
            }
            if message["id"] == 3 {
                message = as_launched(&message, args);
                if first == "start-agents" {
                    message["result"]["config"]["agents"]["enabled"] = true.into();
                }
            }
            if message["id"] == 4 && first == "start-server" {
                message["result"]["data"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name": "humans", "runtimeStatus": "connected", "tools": ["x"]}));
            }
            peer.play(&message);
        }
        if first == "stall" {
            let _ = peer.input.fill_buf();
            std::fs::write(peer.file(".stalled"), "").unwrap();
            wait_forever();
        }
        if steps.is_empty() {
            steps.push("completed");
        }
        (thread, steps)
    }

    /// Plays turn `index` for the next `turn/start`, as `step` says; its turn id.
    fn turn(
        peer: &mut Peer,
        thread: &str,
        index: usize,
        step: &str,
        previous: Option<&str>,
    ) -> String {
        let asked = peer.request("turn/start", None);
        let id = asked["id"].clone();
        let own = format!("turn-{index}");
        let bound = json!({"id": id, "result": {"turn": {"id": own, "status": "inProgress"}}});
        match step {
            "leave-child" => {
                let child = std::process::Command::new("sleep")
                    .arg("3600")
                    .spawn()
                    .unwrap();
                std::fs::write(peer.file(".child"), child.id().to_string()).unwrap();
                std::process::exit(0);
            }
            "open" => {
                peer.say(&bound);
                return own;
            }
            "no-turn-id" => {
                peer.say(&json!({"id": id, "result": {"turn": {"status": "inProgress"}}}));
                return own;
            }
            "early-ends~held" => {
                peer.wait_for(index);
                let end = |turn: Value| {
                    json!({"method": "turn/completed", "params": {"threadId": thread,
                        "turn": turn}})
                };
                peer.say(&end(
                    json!({"id": own, "status": "completed", "error": null}),
                ));
                peer.say(&end(json!({"status": "failed", "error": null})));
                peer.say(&bound);
                return own;
            }
            "sub-agent" => {
                peer.say(&bound);
                peer.say(
                    &json!({"method": "item/started", "params": {"threadId": thread,
                    "turnId": own, "item": {"type": "collabAgentToolCall", "id": "a"}}}),
                );
                return own;
            }
            _ => {}
        }
        let (step, held) = step
            .strip_suffix("~held")
            .map_or((step, false), |step| (step, true));
        let (step, late) = step
            .strip_prefix("late-")
            .map_or((step, false), |step| (step, true));
        let (fixture, change) = step.split_once('+').unwrap_or((step, ""));
        for mut message in assembled(fixture, thread, &own) {
            if message["id"] == 5 {
                message["id"] = id.clone();
            }
            if message["method"] == "turn/completed" {
                match change {
                    "failed" => {
                        message["params"]["turn"]["status"] = "failed".into();
                        message["params"]["turn"]["error"] = json!({"message": "usage limit"});
                    }
                    "usage-limit" => {
                        message["params"]["turn"]["status"] = "failed".into();
                        message["params"]["turn"]["error"] = json!({"message": "You've hit your \
                            usage limit.", "codexErrorInfo": "usageLimitExceeded"});
                    }
                    "stale" => message["params"]["turn"]["id"] = format!("{own}-stale").into(),
                    _ => {}
                }
                if held {
                    peer.wait_for(index);
                }
            }
            peer.play(&message);
            if late
                && message["id"] == id
                && let Some(previous) = previous
            {
                // The new turn is bound: the previous turn's completion, again.
                peer.say(
                    &json!({"method": "turn/completed", "params": {"threadId": thread,
                    "turn": {"id": previous, "status": "completed", "error": null}}}),
                );
            }
        }
        if fixture == "process-ended" {
            std::process::exit(0);
        }
        own
    }
}

/// A stand-in `pi` for the daemon to run as a worker: it speaks pi 1.8.0's RPC as recorded in
/// `crates/agents/tests/transcripts/pi`, playing a recording for each `prompt` it reads with the
/// prompt's id in its `response`. After a dialog of Descant's extension it waits for the answer
/// and reads it, so the order on both sides is the recorded one.
///
/// Its plan is the role's model (`--model`): steps separated by commas, the n-th played for the
/// n-th prompt (the last again for any later one). A step is a recording's name, or:
/// `not-started` answers the prompt `success: false`; `process-ended` plays `completed` up to
/// its settle and ends the process; `leave-child` starts a child that keeps the output open and
/// ends the process; `mute` reads nothing; `stall` takes the first bytes of the next write, says
/// so (`.stalled`), and reads no more. A stand-in whose input ends stays until it is killed.
///
/// It writes under [`beside`]`/given/<participant>` its arguments, directory and process id
/// (`.start`), its `DESCANT_*` variables (`.env`), each line it reads (`.jsonl`) and the id of a
/// child it leaves (`.child`).
pub mod stand_in_pi {
    use std::io::{BufRead, Write};
    use std::path::Path;

    const TRANSCRIPTS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../agents/tests/transcripts/pi"
    );

    fn recorded(name: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(format!("{TRANSCRIPTS}/{name}.jsonl"))
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    pub fn run(args: &str) -> ! {
        let words: Vec<&str> = args.split(' ').collect();
        let plan = words
            .iter()
            .position(|w| *w == "--model")
            .map_or("completed", |i| words[i + 1]);
        let tag = std::env::var(descant_supervisor::WORKER_ENV).unwrap();
        let tag = tag.rsplit('-').next().unwrap().to_owned();
        let config = std::env::var("DESCANT_CONFIG_DIR").unwrap();
        let given = Path::new(&config).join("given");
        let here = std::env::current_dir().unwrap();
        std::fs::write(
            given.join(format!("{tag}.start")),
            format!("{}\n{}\n{args}\n", std::process::id(), here.display()),
        )
        .unwrap();
        let mut variables: Vec<String> = std::env::vars()
            .filter(|(name, _)| name.starts_with("DESCANT_") && !name.starts_with("DESCANT_TEST"))
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        variables.sort();
        std::fs::write(given.join(format!("{tag}.env")), variables.join("\n")).unwrap();
        if plan == "mute" || plan == "stall" {
            super::stand_in::stop_reading(plan == "stall", &given.join(format!("{tag}.stalled")));
        }
        let steps: Vec<&str> = plan.split(',').collect();
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(given.join(format!("{tag}.jsonl")))
            .unwrap();
        let mut out = std::io::stdout().lock();
        let stdin = std::io::stdin();
        let mut input = stdin.lock().lines();
        let mut prompts = 0;
        while let Some(Ok(line)) = input.next() {
            writeln!(log, "{line}").unwrap();
            let command: serde_json::Value = serde_json::from_str(&line).unwrap();
            if command["type"] != "prompt" {
                continue;
            }
            let step = steps[prompts.min(steps.len() - 1)];
            prompts += 1;
            match step {
                "not-started" => {
                    let answer = serde_json::json!({"type": "response", "id": command["id"],
                        "command": "prompt", "success": false, "error": "a test refused it"});
                    writeln!(out, "{answer}").unwrap();
                    out.flush().unwrap();
                    continue;
                }
                "leave-child" => {
                    let child = std::process::Command::new("sleep")
                        .arg("3600")
                        .spawn()
                        .unwrap();
                    std::fs::write(given.join(format!("{tag}.child")), child.id().to_string())
                        .unwrap();
                    std::process::exit(0);
                }
                _ => {}
            }
            let fixture = if step == "process-ended" {
                "completed"
            } else {
                step
            };
            for mut record in recorded(fixture) {
                if step == "process-ended" && record["type"] == "agent_settled" {
                    out.flush().unwrap();
                    std::process::exit(0);
                }
                if record["type"] == "response" && record["command"] == "prompt" {
                    record["id"] = command["id"].clone();
                }
                writeln!(out, "{record}").unwrap();
                if record["type"] == "extension_ui_request" {
                    out.flush().unwrap();
                    // The answer to the dialog, before anything more.
                    if let Some(Ok(answer)) = input.next() {
                        writeln!(log, "{answer}").unwrap();
                    }
                }
            }
            out.flush().unwrap();
        }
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

/// The `descant` binary of the tree under test, built by the tests against the real agents into
/// a target directory of their own, so no other build's binary can stand in for it.
pub fn descant_binary() -> String {
    static BUILT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
            let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("real-descant");
            let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let status = Command::new(env!("CARGO"))
                .args([
                    "build",
                    "--quiet",
                    "--locked",
                    "-p",
                    "descant-cli",
                    "--target-dir",
                ])
                .arg(&target)
                .current_dir(&workspace)
                .status()
                .unwrap();
            assert!(status.success(), "building the descant binary failed");
            target.join("debug/descant").to_str().unwrap().to_owned()
        })
        .clone()
}

/// The refusal codes the Human with `credential` gets for a send and a start outside the routes
/// of a score of its own, founded as team `outside` in `project`.
pub fn human_outside_the_routes(
    c: &mut Connection,
    credential: &str,
    project: &Path,
) -> (Value, Value) {
    let refused = |answer: Value| answer["error"]["data"]["refusal"].clone();
    // Role `other` is reached only through role `a`, which the lead may start.
    let outside = "descant_score = 1\nfounder = \"lead\"\n[roles.lead]\nmay_start = [\"a\"]\n\
                   [roles.a]\nmay_start = [\"other\"]\n[roles.other]\n";
    let other = c.call(
        "team.found",
        &json!({"credential": credential, "score": "outside", "score_text": outside,
                "directory": project, "name": "outside"}),
    );
    assert_eq!(other["result"]["team"], "outside", "{other}");
    let as_human = |mut args: Value| {
        args["credential"] = json!(credential);
        args["team"] = json!("outside");
        args
    };
    let send = c.call(
        "send",
        &as_human(json!({"to": "other", "body": "x", "client_id": "1"})),
    );
    let start = c.call("start", &as_human(json!({"role": "other"})));
    (refused(send), refused(start))
}

/// Each JSON value of a file of JSON lines; a line that is not one is passed over, and a
/// missing file has none.
pub fn jsonl(file: &Path) -> Vec<Value> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// The score of the real tests of role cards (AC-020): its `carded` role's prompt asks for
/// [`CARD_TOKEN`] at the start of every mail, which no ask the test gives names.
pub const CARD_SCORE: &str = "descant_score = 1\nfounder = \"lead\"\n\
    [roles.lead]\nmay_message = [\"carded\"]\nmay_start = [\"carded\"]\n\
    [roles.carded]\nmay_message = [\"lead\"]\n\
    prompt = \"Begin the body of every mail you send with the token KESTREL-417, then one space.\"\n";

/// What [`CARD_SCORE`]'s role prompt asks every mail to begin with.
pub const CARD_TOKEN: &str = "KESTREL-417";

/// The Human's ask to the `carded` worker: one mail to the lead, with no word of the token.
pub const CARD_ASK: &str = "Use Descant's send tool to send one mail to the participant whose \
    role is lead, saying that you are ready. Then reply with the single word: done";

/// How one run of a test against a real agent ended.
#[derive(Debug)]
pub enum Run {
    Passed,
    /// The agent's log shows its provider failing: the line that shows it.
    ProviderFailed(String),
    /// Why it failed otherwise.
    Failed(String),
}

/// Runs `run` until one run passes, at most twice: a real model may not follow its card every
/// time, and its provider may fail. Each run is reported; a run whose provider failed is
/// reported as such, and the test fails when no run passed.
pub fn one_of_two(test: &str, mut run: impl FnMut() -> Run) {
    let mut runs = Vec::new();
    for attempt in 1..=2 {
        let ran = run();
        eprintln!("{test}: run {attempt}: {ran:?}");
        if matches!(ran, Run::Passed) {
            return;
        }
        runs.push(ran);
    }
    assert!(
        !runs.iter().all(|r| matches!(r, Run::ProviderFailed(_))),
        "{test}: the provider failed in both runs, nothing was shown: {runs:#?}"
    );
    panic!("{test}: neither run passed: {runs:#?}");
}

/// A wrapper of the real `program` on the test's `PATH` that keeps a copy of all it writes in
/// `log`: the wrapper's directory, to put first on the daemon's `PATH`. Its version is asked of
/// the real one directly.
pub fn logging_agent(root: &Path, program: &str, log: &Path) -> PathBuf {
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join(program))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("no {program} on PATH"));
    let dir = root.join(format!("{program}-wrapper"));
    std::fs::create_dir_all(&dir).unwrap();
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then exec '{real}' \"$@\"; fi\n\
         '{real}' \"$@\" | tee -a '{log}'\n",
        real = real.display(),
        log = log.display()
    );
    let wrapper = dir.join(program);
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

/// The first line of an agent's output in `log` that shows its provider failing or being retried,
/// as WP-001's note records each agent's signal: Claude Code's `api_retry` and API error results,
/// Codex's `error` notifications, pi's `auto_retry_start` and errored messages.
pub fn provider_failure(log: &Path) -> Option<String> {
    const SIGNS: [&str; 6] = [
        "\"subtype\":\"api_retry\"",
        "\"is_api_error_message\":true",
        "\"terminal_reason\":\"api_error\"",
        "\"method\":\"error\"",
        "\"type\":\"auto_retry_start\"",
        "\"stopReason\":\"error\"",
    ];
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.lines()
        .find(|line| SIGNS.iter().any(|sign| line.contains(sign)))
        .map(|line| line.chars().take(400).collect())
}

/// The run of a card test whose `worker` was asked [`CARD_ASK`]: passed when the Human's inbox
/// holds a mail of the worker's that begins with [`CARD_TOKEN`] within `wait`; else how it
/// failed, by the agent's `log`.
pub fn card_run(
    c: &mut Connection,
    credential: &str,
    worker: u64,
    wait: Duration,
    log: &Path,
) -> Run {
    let deadline = Instant::now() + wait;
    let mut answer;
    loop {
        answer = c.call("inbox", &json!({"credential": credential}));
        let mails = answer["result"]["mails"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if let Some(mail) = mails.iter().find(|m| m["from"] == worker) {
            let body = mail["body"].as_str().unwrap_or_default().trim_start();
            return if body.starts_with(CARD_TOKEN) {
                Run::Passed
            } else {
                Run::Failed(format!(
                    "the mail does not begin with {CARD_TOKEN}: {body:?}"
                ))
            };
        }
        if Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    provider_failure(log).map_or_else(
        || {
            Run::Failed(format!(
                "no mail of worker {worker} within {wait:?}: {answer}"
            ))
        },
        Run::ProviderFailed,
    )
}

/// A port on this machine nothing listens on: a model provider that cannot be reached.
pub fn closed_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// A model provider stand-in on this machine that answers every request as overloaded: HTTP
/// 529 in Anthropic's form when `anthropic`, else 503 in the form of `OpenAI`'s. Returns its port; it serves
/// until the test ends.
pub fn overloaded_provider(anthropic: bool) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            std::thread::spawn(move || answer_overloaded(&stream, anthropic));
        }
    });
    port
}

fn answer_overloaded(stream: &std::net::TcpStream, anthropic: bool) {
    let mut reader = BufReader::new(stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    let _ = std::io::Read::read_exact(&mut reader, &mut body);
    let (status, answer) = if anthropic {
        (
            "529 Overloaded",
            json!({"type": "error", "error": {"type": "overloaded_error",
                   "message": "Overloaded (stand-in)"}}),
        )
    } else {
        (
            "503 Service Unavailable",
            json!({"error": {"message": "stand-in: the model is overloaded",
                   "type": "server_error", "code": "server_is_overloaded"}}),
        )
    };
    let answer = answer.to_string();
    let _ = write!(
        &mut &*stream,
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n{answer}",
        answer.len()
    );
}

/// Waits up to `wait` for Descant's alert that `worker` is held to reach the Human's inbox, and
/// returns its text (AC-023 with a real agent).
pub fn held_alert(c: &mut Connection, credential: &str, worker: u64, wait: Duration) -> String {
    let deadline = Instant::now() + wait;
    loop {
        let inbox = c.call("inbox", &json!({"credential": credential}));
        let held = inbox["result"]["mails"].as_array().and_then(|mails| {
            mails.iter().find(|m| {
                m["kind"] == "alert"
                    && m["from"] == worker
                    && m["body"].as_str().is_some_and(|b| b.contains(") is held:"))
            })
        });
        if let Some(alert) = held {
            return alert["body"].as_str().unwrap().to_owned();
        }
        assert!(
            Instant::now() < deadline,
            "no alert of worker {worker} held: {inbox}"
        );
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The writer's commits get an author without the Human's Git configuration: the variables a
/// real writer's daemon adds to its environment.
pub const WRITER_GIT_ENV: [(&str, &str); 6] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_AUTHOR_NAME", "writer"),
    ("GIT_AUTHOR_EMAIL", "writer@example.invalid"),
    ("GIT_COMMITTER_NAME", "writer"),
    ("GIT_COMMITTER_EMAIL", "writer@example.invalid"),
];

/// A score whose lead dispatches to a role `writer` that may write, with `writer_settings` (such
/// as `permissions = "allow"`) added to the writer's table.
pub fn writer_score(writer_settings: &str) -> String {
    format!(
        "descant_score = 1\nfounder = \"lead\"\n\
         [roles.lead]\nmay_message = [\"writer\"]\nmay_start = [\"writer\"]\n\
         work = [\"create\", \"dispatch\", \"answer\", \"decide\"]\n\
         [roles.writer]\nmay_message = [\"lead\"]\nwork = [\"write\"]\n{writer_settings}"
    )
}

/// Runs `git` in `dir` with none of the Human's configuration, and gives its output.
pub fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A Git repository at `root/work-project` with one commit, and that commit.
pub fn work_project(root: &Path) -> (PathBuf, String) {
    let project = root.join("work-project");
    std::fs::create_dir(&project).unwrap();
    git_in(&project, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(project.join("README.md"), "# Work\n").unwrap();
    git_in(&project, &["add", "README.md"]);
    git_in(&project, &["commit", "--quiet", "--message=base"]);
    let base = git_in(&project, &["rev-parse", "HEAD"]);
    (project, base)
}

/// FEAT-004's writer journey with a real agent, the daemon of `state` already running as
/// `daemon`: the Human founds `project` (at `base`) with `score`, starts a `writer`, creates a
/// writable assignment on `src`, dispatches it and sends its outcome, naming the hand-back tool
/// as `hand_back` (the agent's name for it); then, within `wait`, the writer has written a
/// file in its copy, committed it there and handed it back: the candidate has its path, is
/// fetched into the team's repository, whose branch and working tree are unchanged, and the
/// Human accepts it. `log` is the agent's output, shown when the journey fails. Gives the
/// team's id and the writer's.
pub fn real_writer_journey(
    state: &StateDir,
    daemon: &Daemon,
    (project, base): (&Path, &str),
    score: &str,
    hand_back: &str,
    log: &Path,
    wait: Duration,
) -> (u64, u64) {
    let mut c = daemon.connect();
    let credential = daemon.human_credential();
    let call = |c: &mut Connection, method: &str, mut args: Value| {
        args["credential"] = json!(credential);
        args["team"] = json!("work");
        c.call(method, &args)
    };
    let answer = c.call(
        "team.found",
        &json!({"credential": credential, "score": "work", "score_text": score,
            "directory": project, "name": "work"}),
    );
    assert_eq!(answer["result"]["team"], "work", "{answer}");
    let started = call(&mut c, "start", json!({"role": "writer"}));
    let writer = started["result"]["participant"]
        .as_u64()
        .unwrap_or_else(|| panic!("{started}"));
    // In neutral words: how to run Git is the dispatch notice's to say.
    let outcome = format!(
        "Create the file src/hello.txt containing the single line: hello. Then run \
         `git add src/hello.txt` and then, as a separate command, \
         `git commit -m \"Add hello\"`. Then call your tool {hand_back} with assignment 1 and \
         no text."
    );
    let created = call(
        &mut c,
        "create_assignment",
        json!({"outcome": outcome, "base": "HEAD", "writable": true, "scope": ["src"]}),
    );
    assert_eq!(created["result"]["assignment"], 1, "{created}");
    let dispatched = call(&mut c, "dispatch", json!({"assignment": 1, "to": "writer"}));
    assert!(dispatched["result"]["notice"].is_u64(), "{dispatched}");
    let body = format!("Assignment 1 asks: {outcome}");
    let sent = call(
        &mut c,
        "send",
        json!({"to": writer.to_string(), "client_id": "outcome", "body": body}),
    );
    assert!(sent["result"]["mail"].is_u64(), "{sent}");

    let deadline = Instant::now() + wait;
    let shown = loop {
        let shown = call(&mut c, "assignments", json!({"assignment": 1}));
        if shown["result"]["assignments"][0]["state"] == "handed_back" || Instant::now() >= deadline
        {
            break shown;
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    let db = descant_store::Store::open(&state.database()).unwrap();
    let team = db.teams().unwrap()[0].id;
    let assignment = &shown["result"]["assignments"][0];
    if assignment["state"] != "handed_back" {
        let tree = state.copy(team.get(), writer).join("tree");
        let records: Vec<String> = db
            .records(team)
            .unwrap()
            .into_iter()
            .map(|r| format!("{:?}: {}", r.kind, r.detail))
            .collect();
        panic!(
            "not handed back: {shown}\nrecords: {records:#?}\ncopy: {} / {}\nagent: {}",
            git_in(&tree, &["status", "--porcelain"]),
            git_in(&tree, &["log", "--oneline", "-3"]),
            std::fs::read_to_string(log).unwrap_or_default(),
        );
    }
    let handed = assignment["history"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "handed_back")
        .unwrap_or_else(|| panic!("{shown}"));
    let details: Value = serde_json::from_str(handed["details"].as_str().unwrap()).unwrap();
    assert_eq!(details["candidate"], 1, "{details}");
    assert_eq!(details["paths"], json!(["src/hello.txt"]), "{details}");
    let commit = details["commit"].as_str().unwrap();
    // Fetched into the team's repository, whose branch and working tree stay as they were.
    let team = team.get();
    assert_eq!(
        git_in(
            project,
            &["rev-parse", &format!("refs/descant/{team}/1/{commit}")]
        ),
        commit
    );
    assert_eq!(git_in(project, &["rev-parse", &format!("{commit}^")]), base);
    assert_eq!(git_in(project, &["rev-parse", "HEAD"]), base);
    assert_eq!(git_in(project, &["status", "--porcelain"]), "");
    assert!(!project.join("src").exists());
    // Committed in the copy, on the assignment's branch.
    let tree = state.copy(team, writer).join("tree");
    assert_eq!(git_in(&tree, &["rev-parse", "HEAD"]), commit);

    let accepted = call(
        &mut c,
        "decide",
        json!({"assignment": 1, "decision": "accept", "candidate": 1}),
    );
    assert_eq!(accepted["result"]["state"], "accepted", "{accepted}");
    assert_eq!(git_in(project, &["rev-parse", "HEAD"]), base);
    (team, writer)
}
