//! The first journey with a real, interactive Claude Code session (FEAT-003/WP-007): AC-001,
//! AC-004 and AC-005 for Claude Code.
//!
//! The test calls the model provider, so it runs only when `DESCANT_REAL_CLAUDE_TOKEN_FILE`
//! names a file holding a token from `claude setup-token`, as for the workers' tests in
//! `crates/daemon/tests`; otherwise it says it was skipped and passes. Claude Code runs in a
//! pseudo-terminal and is typed into like a person, with `haiku`, a configuration directory and
//! a home of the test's own that `descant setup --yes` sets up, and a state directory in which no
//! daemon ever ran: the session's `found` starts it. The worker is a real Claude Code too. The
//! Human's own `~/.claude/settings.json` is compared byte for byte before and after, and
//! `~/.claude.json`, which the Human's running sessions rewrite, is checked to name neither
//! Descant's server nor the test's directories.
//!
//! Claude Code gives its MCP servers its environment without `CLAUDE_CODE_OAUTH_TOKEN`, so the
//! daemon the session's `found` starts, and its workers, have no token; a person's workers use
//! the login in their Claude Code home, which the test's home does not have. A `claude` found
//! first on `PATH` stands in for that login: it reads the token from the file and runs the real
//! `claude`, so the token is written nowhere.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;

mod common;

use common::mcp::Mcp;
use common::pty::Terminal;
use common::stderr;

const TOKEN_FILE_ENV: &str = "DESCANT_REAL_CLAUDE_TOKEN_FILE";

/// How long a real turn, or a worker's reply, may take.
const TURN: Duration = Duration::from_secs(240);

/// The test's own Claude Code and Descant: a home, a configuration directory, a project, and a
/// state directory with no daemon.
struct World {
    dir: tempfile::TempDir,
    token: String,
    /// `PATH`, with the `claude` that gives the token first.
    path: std::ffi::OsString,
}

impl World {
    fn new(token: String, token_file: &Path) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let real = which("claude").expect("claude on PATH");
        let wrapper = bin.join("claude");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nCLAUDE_CODE_OAUTH_TOKEN=$(cat '{}')\nexport CLAUDE_CODE_OAUTH_TOKEN\n\
                 exec '{}' \"$@\"\n",
                token_file.display(),
                real.display()
            ),
        )
        .unwrap();
        common::chmod(&wrapper, 0o700);
        let mut path = bin.into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        let world = Self { dir, token, path };
        for dir in ["home", "claude-config", "project", "descant-config"] {
            std::fs::create_dir(world.path(dir)).unwrap();
        }
        // Claude Code's first start asks for a theme and whether to trust the folder; a person
        // answered both long ago. Its tools from Descant's server need no prompt.
        let project = world.path("project").display().to_string();
        std::fs::write(
            world.path("claude-config/.claude.json"),
            json!({"hasCompletedOnboarding": true, "theme": "dark",
                   "projects": {project: {"hasTrustDialogAccepted": true}}})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            world.path("claude-config/settings.json"),
            json!({"permissions": {"allow": ["mcp__descant"], "defaultMode": "default"}})
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            world.path("descant-config/config.toml"),
            "[workers]\nagent = \"claude-code\"\nmodel = \"haiku\"\n",
        )
        .unwrap();
        world
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn state(&self) -> PathBuf {
        self.path("state")
    }

    /// The environment every program of the test runs in.
    fn env(&self, command: &mut Command) {
        // Nothing of a Claude Code the test itself may run in.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("CLAUDE") {
                command.env_remove(key);
            }
        }
        command
            .env("HOME", self.path("home"))
            .env("PATH", &self.path)
            .env("CLAUDE_CONFIG_DIR", self.path("claude-config"))
            .env("CLAUDE_CODE_OAUTH_TOKEN", &self.token)
            .env("DESCANT_STATE_DIR", self.state())
            .env("DESCANT_CONFIG_DIR", self.path("descant-config"))
            .env("DISABLE_AUTOUPDATER", "1")
            .env_remove("ANTHROPIC_API_KEY");
    }

    fn descant(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_descant"));
        command.args(args).stdin(Stdio::null());
        self.env(&mut command);
        command.output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.descant(args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        String::from_utf8(out.stdout).unwrap()
    }

    /// An interactive Claude Code in the project, ready for a prompt.
    fn claude(&self) -> Terminal {
        let mut command = Command::new("claude");
        command
            .args(["--model", "haiku"])
            .current_dir(self.path("project"));
        self.env(&mut command);
        let terminal = Terminal::spawn(&command);
        assert!(
            terminal.wait_for(0, Duration::from_secs(60), |text| text
                .contains("Claude Code")),
            "Claude Code did not start:\n{}",
            terminal.text_since(0)
        );
        // Its prompt takes keys a moment after the banner.
        std::thread::sleep(Duration::from_secs(4));
        terminal
    }

    /// `descant status`, waited on until `found` holds, at most `wait`.
    fn status_until(&self, wait: Duration, found: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + wait;
        loop {
            let out = self.descant(&["status"]);
            let status = String::from_utf8_lossy(&out.stdout).into_owned();
            if out.status.success() && found(&status) {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "status did not come to hold:\n{status}{}",
                stderr(&out)
            );
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    /// The text of every transcript Claude Code wrote for the project.
    fn transcripts(&self) -> String {
        let mut text = String::new();
        let projects = self.path("claude-config/projects");
        for dir in std::fs::read_dir(&projects).into_iter().flatten().flatten() {
            for file in std::fs::read_dir(dir.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                if file.path().extension().is_some_and(|e| e == "jsonl") {
                    text.push_str(&std::fs::read_to_string(file.path()).unwrap_or_default());
                }
            }
        }
        text
    }

    /// The peer worker's participant id, from `status`.
    fn peer(&self) -> u64 {
        let status = self.ok(&["status"]);
        status
            .lines()
            .find_map(|line| line.trim().split_once(" peer: "))
            .and_then(|(id, _)| id.trim().parse().ok())
            .unwrap_or_else(|| panic!("no peer in:\n{status}"))
    }

    /// A `descant mcp` speaking as the peer, with its credential, as its agent does.
    fn as_peer(&self, peer: u64) -> Mcp {
        let mut command = Command::new(env!("CARGO_BIN_EXE_descant"));
        let credential = self.state().join(format!("workers/{peer}.credential"));
        command.arg("mcp").arg("--credential-file").arg(credential);
        self.env(&mut command);
        Mcp::spawn(command)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        // Whatever failed, the daemon the session started, and its workers, end with the test.
        let _ = self.descant(&["daemon", "stop"]);
    }
}

/// Whether `status` lists mail `id` as not acknowledged.
fn unacknowledged(status: &str, id: u64) -> bool {
    status.contains(&format!("    mail {id}: "))
}

fn files_of_the_human() -> (Option<Vec<u8>>, PathBuf) {
    let home = std::env::home_dir().unwrap();
    (
        std::fs::read(home.join(".claude/settings.json")).ok(),
        home.join(".claude.json"),
    )
}

/// The token, and the file holding it.
fn token() -> Option<(String, PathBuf)> {
    let Some(file) = std::env::var_os(TOKEN_FILE_ENV) else {
        eprintln!("SKIPPED: set {TOKEN_FILE_ENV} to run against the real Claude Code");
        return None;
    };
    let file = std::path::absolute(Path::new(&file)).unwrap();
    let token = std::fs::read_to_string(&file)
        .expect("the token file")
        .trim()
        .to_owned();
    Some((token, file))
}

fn which(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
}

#[test]
fn real_a_person_starts_a_first_team_from_an_attended_claude_code_session() {
    let Some((token, token_file)) = token() else {
        return;
    };
    let (settings_before, claude_json) = files_of_the_human();
    let world = World::new(token, &token_file);
    world.ok(&["setup", "--yes"]);
    assert!(!world.state().join("daemon.sock").exists());

    let mut session = world.claude();
    let peer = first_team(&world, &mut session);
    let mut peer_mcp = world.as_peer(peer);
    interrupted_by_the_next_prompt(&world, &mut session, &mut peer_mcp);
    closed_mid_turn(&world, session, &mut peer_mcp);
    with_the_daemon_stopped(&world);
    drop(peer_mcp);

    // The Human's own Claude Code files.
    let (settings_after, _) = files_of_the_human();
    assert_eq!(
        settings_after, settings_before,
        "~/.claude/settings.json changed"
    );
    let theirs = std::fs::read_to_string(&claude_json).unwrap_or_default();
    let ours = world.dir.path().display().to_string();
    assert!(
        !theirs.contains(&ours),
        "~/.claude.json names the test's directories"
    );
    assert!(
        serde_json::from_str::<serde_json::Value>(&theirs)
            .is_ok_and(|v| v["mcpServers"].get("descant").is_none()),
        "~/.claude.json holds a server descant, or is not JSON"
    );
}

/// AC-001: the person founds `lead-peer`, starts a worker and sends it mail from the session;
/// the worker's reply wakes the idle session, whose completed turn acknowledges it. Gives the
/// worker's participant id.
fn first_team(world: &World, session: &mut Terminal) -> u64 {
    let mark = session.mark();
    session.type_line(
        "Use Descant's tools. Call found with the score lead-peer. Then call start with the role \
         peer. Then call send to the role peer with this text: Please answer me with one mail \
         whose text is exactly PONG-7 and nothing else. Then end your turn; do not wait or poll.",
    );
    let status = world.status_until(TURN, |s| s.contains(" peer: claude-code, running"));
    assert!(
        status.contains("team lead-peer (score lead-peer)"),
        "{status}"
    );
    let peer = world.peer();
    // The reply wakes the idle session: Claude Code gives the waiter's text as a hook's feedback,
    // and the woken turn, which reads the reply, acknowledges it on completing.
    assert!(
        session.wait_for(mark, TURN, |t| {
            t.split_once("Stop hook feedback")
                .is_some_and(|(_, after)| after.contains("PONG-7"))
        }),
        "the session was not woken with the reply:\n{}",
        session.text_since(mark)
    );
    world.status_until(TURN, |s| s.contains("  mail: all acknowledged"));
    assert!(world.transcripts().contains("PONG-7"));
    peer
}

/// Types a prompt that holds the turn open at Claude Code's permission prompt, to write a file.
fn hold_a_turn(session: &mut Terminal, n: u32) {
    let mark = session.mark();
    session.type_line(&format!(
        "Create the file note-{n}.txt containing the word hi, with your Write tool."
    ));
    assert!(
        session.wait_for(mark, TURN, |t| t.contains("Do you want to")),
        "no permission prompt:\n{}",
        session.text_since(mark)
    );
}

/// Sends `body` to the Human as the peer, and gives the mail's id.
fn peer_sends(peer: &mut Mcp, body: &str, client_id: &str) -> u64 {
    let sent = peer
        .call(
            "send",
            &json!({"to": "lead", "body": body, "client_id": client_id}),
        )
        .unwrap();
    sent["mail"].as_u64().unwrap_or_else(|| panic!("{sent}"))
}

/// AC-004: a turn interrupted by the next prompt leaves its mail unacknowledged, and the next
/// turn is given it again with its mark.
fn interrupted_by_the_next_prompt(world: &World, session: &mut Terminal, peer: &mut Mcp) {
    hold_a_turn(session, 300);
    let held = peer_sends(
        peer,
        "INTERRUPTED-3: a mail for the next turn",
        "interrupted-3",
    );
    session.key(b"\x1b");
    std::thread::sleep(Duration::from_secs(3));
    // The next turn is given the mail, and is interrupted in turn.
    hold_a_turn(session, 301);
    world.status_until(TURN, |s| {
        s.contains(&format!("    mail {held}: ")) && s.contains("offered")
    });
    session.key(b"\x1b");
    std::thread::sleep(Duration::from_secs(3));
    let status = world.ok(&["status"]);
    assert!(
        unacknowledged(&status, held),
        "acknowledged by an interrupted turn:\n{status}"
    );
    session.type_line("Say OK and nothing else.");
    world.status_until(TURN, |s| !unacknowledged(s, held));
    let transcripts = world.transcripts();
    assert!(
        transcripts.contains(r#"\"given_again\": true"#)
            || transcripts.contains(r#"\"given_again\":true"#),
        "the mail was not given again with its mark"
    );
}

/// AC-004: the session closed mid-turn leaves its mail unacknowledged; a new session that
/// attends the team is given it again.
fn closed_mid_turn(world: &World, mut session: Terminal, peer: &mut Mcp) {
    hold_a_turn(&mut session, 302);
    let closed = peer_sends(peer, "CLOSED-5: a mail for the next session", "closed-5");
    session.key(b"\x1b");
    std::thread::sleep(Duration::from_secs(3));
    hold_a_turn(&mut session, 303);
    world.status_until(TURN, |s| {
        s.contains(&format!("    mail {closed}: ")) && s.contains("offered")
    });
    session.close();
    world.status_until(TURN, |s| {
        unacknowledged(s, closed) && !s.contains("offered")
    });
    let mut second = world.claude();
    let mark = second.mark();
    second.type_line("Call Descant's attend tool with the team lead-peer, then say OK.");
    assert!(
        second.wait_for(mark, TURN, |t| t.contains("OK")),
        "{}",
        second.text_since(mark)
    );
    second.type_line("Say which mail you were given, in one line.");
    world.status_until(TURN, |s| !unacknowledged(s, closed));
}

/// AC-005: with the daemon stopped, a session starts and completes a turn, and its tool call
/// says the team is unreachable.
fn with_the_daemon_stopped(world: &World) {
    world.ok(&["daemon", "stop"]);
    let mut third = world.claude();
    let mark = third.mark();
    third.type_line("Call Descant's team tool once and tell me in one line what it answered.");
    // The turn completes, as Claude Code's own "done" after the answer shows, and the tool's
    // answer, kept in the transcript, is the refusal `daemon_unreachable`.
    assert!(
        third.wait_for(mark, TURN, |t| t
            .split_once("Called descant")
            .is_some_and(|(_, after)| after.contains("done"))),
        "the turn did not complete:\n{}",
        third.text_since(mark)
    );
    assert!(
        world.transcripts().contains("daemon_unreachable"),
        "the tool's answer did not say the daemon is unreachable"
    );
}

/// The terminal the journey types into, with a shell instead of Claude Code: what is typed
/// reaches the program, and what it draws is read back without control sequences.
#[test]
fn the_terminal_types_like_a_person() {
    let mut command = Command::new("sh");
    command.args([
        "-c",
        "printf '\\033[1mready\\033[0m\\n'; read line; echo \"got:$line\"",
    ]);
    let mut terminal = Terminal::spawn(&command);
    assert!(terminal.wait_for(0, Duration::from_secs(10), |t| t.contains("ready")));
    terminal.type_line("hello there");
    assert!(
        terminal.wait_for(0, Duration::from_secs(10), |t| t
            .contains("got:hello there")),
        "{}",
        terminal.text_since(0)
    );
}
