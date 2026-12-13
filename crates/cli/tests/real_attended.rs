//! The journeys with real, interactive sessions of the three agents (FEAT-003/WP-013): AC-002,
//! AC-004 and AC-005 for Codex and pi, AC-009 and AC-010; and each session using the work tools
//! (FEAT-004/WP-014).
//!
//! These tests call three model providers, so they run only when all of
//! `DESCANT_REAL_CLAUDE_TOKEN_FILE`, `DESCANT_REAL_CODEX_HOME` and `DESCANT_REAL_PI_AGENT_DIR`
//! are set, as for the workers' tests in `crates/daemon/tests`; otherwise each says it was
//! skipped and passes. Each session runs in a pseudo-terminal and is typed into like a person,
//! with each agent's cheapest model, and every agent's home set up by `descant setup --yes`:
//! Claude Code a configuration directory and a home of the test's own, given the token by a
//! `claude` first on `PATH` that reads it from the file; pi an agent directory of the test's own
//! holding a link to the login; Codex the tests' own home, which holds the login, its
//! `config.toml` and `hooks.json` put back as they were found. Codex sessions start with
//! `--dangerously-bypass-hook-trust`, which setup names as what runs its hooks. The daemon is
//! started from the CLI with the test's settings, so the workers it starts find their logins
//! whatever environment an agent gives its MCP servers. The Human's own agent files are
//! compared before and after.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use descant_client::{Client, read_credential};
use descant_protocol::{MailState, StateDir, ViewArgs};
use serde_json::json;

mod common;

use common::mcp::Mcp;
use common::pty::Terminal;
use common::stderr;

const CLAUDE_ENV: &str = "DESCANT_REAL_CLAUDE_TOKEN_FILE";
const CODEX_ENV: &str = "DESCANT_REAL_CODEX_HOME";
const PI_ENV: &str = "DESCANT_REAL_PI_AGENT_DIR";

/// How long a real turn, or a worker's reply, may take: Codex retries a model at capacity
/// after five to six minutes, so a turn may wait out two such retries.
const TURN: Duration = Duration::from_mins(15);

/// How long a conversation's mail may take to settle.
const SETTLE: Duration = Duration::from_mins(30);

/// How long no new mail must arrive before a conversation is taken as settled.
const QUIET: Duration = Duration::from_secs(30);

/// The tests share the Codex home and the logins, so they run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The Human's participant id in every team.
const HUMAN: u64 = 1;

/// The mark every wake's text carries, which each agent keeps in its transcript.
const WAKE: &str = "descant-wake:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Agent {
    ClaudeCode,
    Codex,
    Pi,
}

impl Agent {
    const ALL: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::Pi];

    fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Pi => "pi",
        }
    }

    /// The cheapest model: the journeys are of Descant, not of the answers.
    fn model(self) -> &'static str {
        match self {
            Self::ClaudeCode => "haiku",
            Self::Codex => "gpt-5.6-luna",
            Self::Pi => "openai-codex/gpt-5.6-luna:low",
        }
    }

    fn others(self) -> Vec<Self> {
        Self::ALL.into_iter().filter(|a| *a != self).collect()
    }
}

/// A mail as the tests look at it.
#[derive(Debug, Clone)]
struct Mail {
    id: u64,
    from: u64,
    to: u64,
    state: MailState,
    /// Its text when it is to the Human; empty otherwise.
    body: String,
}

/// The test's own agent homes and Descant: a home, Claude Code's configuration directory, pi's
/// agent directory, a project that is a repository, a room that is not, a state directory, and
/// the Codex home's files as they were found.
struct World {
    _turn: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    root: PathBuf,
    token: String,
    /// `PATH`, with the `claude` that gives the token first.
    path: OsString,
    codex: PathBuf,
    codex_before: Vec<(PathBuf, Option<Vec<u8>>)>,
    humans_before: Vec<Option<Vec<u8>>>,
    started: SystemTime,
}

impl World {
    /// The world, set up and with its daemon running; `None` when the tests against the real
    /// agents are not asked for.
    fn new(test: &str) -> Option<Self> {
        let (Some(token_file), Some(codex), Some(pi)) = (
            std::env::var_os(CLAUDE_ENV),
            std::env::var_os(CODEX_ENV),
            std::env::var_os(PI_ENV),
        ) else {
            eprintln!("{test}: SKIPPED, it needs {CLAUDE_ENV}, {CODEX_ENV} and {PI_ENV}");
            return None;
        };
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let home = std::env::home_dir().unwrap();
        let pi = PathBuf::from(pi).canonicalize().unwrap();
        let codex = PathBuf::from(codex).canonicalize().unwrap();
        assert_ne!(
            Some(&pi),
            home.join(".pi/agent").canonicalize().ok().as_ref()
        );
        assert_ne!(
            Some(&codex),
            home.join(".codex").canonicalize().ok().as_ref()
        );
        assert!(codex.join("auth.json").exists(), "{CODEX_ENV}: no login");
        let token_file = std::path::absolute(Path::new(&token_file)).unwrap();
        let token = std::fs::read_to_string(&token_file)
            .expect("the token file")
            .trim()
            .to_owned();

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for made in [
            "bin",
            "home",
            "claude-config",
            "pi-agent",
            "descant-config",
            "project",
            "room",
        ] {
            std::fs::create_dir(root.join(made)).unwrap();
        }
        let git = Command::new("git")
            .args(["init", "-q"])
            .current_dir(root.join("project"))
            .status()
            .unwrap();
        assert!(git.success());

        let path = claude_code(&root, &token_file);

        // pi: the one login, linked, so pi's lock and its refresh act on the one file.
        std::os::unix::fs::symlink(
            pi.join("auth.json").canonicalize().unwrap(),
            root.join("pi-agent/auth.json"),
        )
        .unwrap();

        let codex_before = codex_home(&root, &codex);

        let world = Self {
            _turn: turn,
            dir,
            root,
            token,
            path,
            codex,
            codex_before,
            humans_before: humans_files(),
            started: SystemTime::now(),
        };
        world.ok(&world.project(), &["setup", "--yes"]);
        world.ok(&world.project(), &["daemon", "start"]);
        Some(world)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn project(&self) -> PathBuf {
        self.path("project")
    }

    fn state(&self) -> StateDir {
        StateDir::at(self.path("state"))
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
            .env("CODEX_HOME", &self.codex)
            .env("PI_CODING_AGENT_DIR", self.path("pi-agent"))
            .env("DESCANT_STATE_DIR", self.path("state"))
            .env("DESCANT_CONFIG_DIR", self.path("descant-config"))
            .env("DISABLE_AUTOUPDATER", "1")
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("OPENAI_API_KEY");
    }

    fn descant(&self, dir: &Path, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_descant"));
        command.args(args).current_dir(dir).stdin(Stdio::null());
        self.env(&mut command);
        command.output().unwrap()
    }

    /// [`World::descant`] that must succeed; what it printed, also kept in the test's output.
    fn ok(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.descant(dir, args);
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            out.status.success(),
            "descant {args:?}: {said}{}",
            stderr(&out)
        );
        println!("$ descant {}\n{said}", args.join(" "));
        said
    }

    /// `descant start <role> --agent <agent> --model <model>`: the started worker's id.
    fn start(&self, dir: &Path, role: &str, agent: Agent) -> u64 {
        let said = self.ok(
            dir,
            &[
                "start",
                role,
                "--agent",
                agent.name(),
                "--model",
                agent.model(),
            ],
        );
        said.lines()
            .next()
            .and_then(|line| line.strip_prefix("participant "))
            .and_then(|rest| rest.split(',').next())
            .and_then(|id| id.parse().ok())
            .unwrap_or_else(|| panic!("not a start: {said}"))
    }

    /// `descant send`: the mail's id.
    fn send(&self, dir: &Path, to: u64, client_id: &str, body: &str) -> u64 {
        let to = to.to_string();
        let said = self.ok(dir, &["send", "--to", &to, "--client-id", client_id, body]);
        said.trim()
            .strip_prefix("mail ")
            .and_then(|id| id.parse().ok())
            .unwrap_or_else(|| panic!("not a send: {said}"))
    }

    /// An interactive session of `agent` in `dir`, ready for a prompt.
    fn session(&self, agent: Agent, dir: &Path) -> Terminal {
        let (program, args, ready): (&str, Vec<&str>, &str) = match agent {
            Agent::ClaudeCode => ("claude", vec!["--model", agent.model()], "Claude Code"),
            Agent::Codex => (
                "codex",
                vec!["--dangerously-bypass-hook-trust", "-m", agent.model()],
                "OpenAI Codex",
            ),
            Agent::Pi => ("pi", vec!["--model", agent.model()], "escape interrupt"),
        };
        let mut command = Command::new(program);
        command.args(args).current_dir(dir);
        self.env(&mut command);
        let terminal = Terminal::spawn(&command);
        assert!(
            terminal.wait_for(0, Duration::from_secs(60), |text| text.contains(ready)),
            "{} did not start:\n{}",
            agent.name(),
            terminal.text_since(0)
        );
        // Its prompt takes keys a moment after the banner.
        std::thread::sleep(Duration::from_secs(5));
        terminal
    }

    /// `descant status`, waited on until `found` holds, at most `wait`.
    fn status_until(&self, wait: Duration, found: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + wait;
        loop {
            let out = self.descant(&self.project(), &["status"]);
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

    /// [`World::status_until`], saying on failure what `session` last drew.
    fn status_seen(
        &self,
        session: &Terminal,
        wait: Duration,
        found: impl Fn(&str) -> bool,
    ) -> String {
        let deadline = Instant::now() + wait;
        loop {
            let out = self.descant(&self.project(), &["status"]);
            let status = String::from_utf8_lossy(&out.stdout).into_owned();
            if out.status.success() && found(&status) {
                return status;
            }
            if Instant::now() > deadline {
                let drawn = session.text_since(0);
                let tail: String = drawn
                    .chars()
                    .rev()
                    .take(6000)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                panic!("status did not come to hold:\n{status}\nthe session drew last:\n{tail}");
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    /// The text of every transcript the three agents wrote since the test started: Claude
    /// Code's and pi's in the test's own directories, Codex's in its home.
    fn transcripts(&self) -> String {
        let mut text = String::new();
        for dir in [
            self.path("claude-config/projects"),
            self.path("pi-agent/sessions"),
            self.codex.join("sessions"),
        ] {
            jsonl_since(&dir, self.started, &mut text);
        }
        text
    }

    /// Every mail of the one open team, oldest first, through `view`, with the text of each mail
    /// to the Human: through `inbox` while it waits, and from the batch that gave it to the
    /// session, in the session's transcript, after. Descant gives the Human no other.
    fn mails(&self) -> Vec<Mail> {
        let state = self.state();
        let credential = read_credential(&state.human_credential()).unwrap();
        let mut client = Client::connect(&state, "test").unwrap();
        let mut texts = batch_texts(&self.transcripts());
        for mail in client.inbox(&credential).unwrap().mails {
            texts.insert(mail.mail, mail.body.as_str().to_owned());
        }
        let mut mails = Vec::new();
        let mut view = client.view(&credential, ViewArgs::default()).unwrap();
        loop {
            let page = view.mail.remove(0);
            for mail in &page.mails {
                mails.push(Mail {
                    id: mail.mail,
                    from: mail.from,
                    to: mail.to,
                    state: mail.state,
                    body: texts.get(&mail.mail).cloned().unwrap_or_default(),
                });
            }
            if !page.older {
                break;
            }
            let args = ViewArgs {
                team: Some(page.team.clone()),
                before: mails.last().map(|m| m.id),
            };
            view = client.view(&credential, args).unwrap();
        }
        mails.reverse();
        mails
    }

    /// Waits until `found` holds of every mail, at most [`TURN`]. Gives every mail then.
    fn mails_until(&self, found: impl Fn(&[Mail]) -> bool) -> Vec<Mail> {
        let deadline = Instant::now() + TURN;
        loop {
            let mails = self.mails();
            if found(&mails) {
                return mails;
            }
            assert!(Instant::now() < deadline, "not there: {mails:#?}");
            std::thread::sleep(Duration::from_secs(3));
        }
    }

    /// Waits until `done` holds of every mail, every mail is acknowledged, and none has come
    /// for [`QUIET`]: the conversation has settled. Gives every mail then.
    fn settle(&self, done: impl Fn(&[Mail]) -> bool) -> Vec<Mail> {
        let deadline = Instant::now() + SETTLE;
        let mut last = (0, Instant::now());
        loop {
            let mails = self.mails();
            let newest = mails.last().map_or(0, |m| m.id);
            if newest != last.0 {
                last = (newest, Instant::now());
            }
            let open = mails
                .iter()
                .filter(|m| m.state != MailState::Acknowledged)
                .count();
            if open == 0 && done(&mails) && last.1.elapsed() >= QUIET {
                return mails;
            }
            if Instant::now() > deadline {
                let status = self.ok(&self.project(), &["status"]);
                panic!("not settled: {open} open; {mails:#?}\n{status}");
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    }

    /// A `descant mcp` speaking as worker `id`, with its credential, as its agent does.
    fn as_worker(&self, id: u64) -> Mcp {
        let mut command = Command::new(env!("CARGO_BIN_EXE_descant"));
        let credential = self.path(&format!("state/workers/{id}.credential"));
        command.arg("mcp").arg("--credential-file").arg(credential);
        self.env(&mut command);
        Mcp::spawn(command)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        // Whatever failed, the daemon and its workers end with the test, and the Codex home's
        // files are put back.
        let _ = self.descant(self.dir.path(), &["daemon", "stop"]);
        for (file, before) in &self.codex_before {
            match before {
                Some(bytes) => std::fs::write(file, bytes).unwrap(),
                None => {
                    let _ = std::fs::remove_file(file);
                }
            }
        }
        if std::thread::panicking() {
            return;
        }
        assert!(
            humans_files() == self.humans_before,
            "the Human's own agent configuration changed"
        );
        let home = std::env::home_dir().unwrap();
        let theirs = std::fs::read_to_string(home.join(".claude.json")).unwrap_or_default();
        assert!(
            !theirs.contains(&self.root.display().to_string()),
            "~/.claude.json names the test's directories"
        );
    }
}

/// Claude Code: the token through a `claude` first on `PATH`; its first start's questions
/// answered as a person answered them long ago; Descant's tools and `sleep` allowed. Gives the
/// `PATH` with that `claude` first.
fn claude_code(root: &Path, token_file: &Path) -> OsString {
    let real = which("claude").expect("claude on PATH");
    let wrapper = root.join("bin/claude");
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
    let mut path = root.join("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let trusted = json!({"hasTrustDialogAccepted": true});
    let projects = json!({
        root.join("project").display().to_string(): trusted,
        root.join("room").display().to_string(): trusted,
    });
    std::fs::write(
        root.join("claude-config/.claude.json"),
        json!({"hasCompletedOnboarding": true, "theme": "dark", "projects": projects}).to_string(),
    )
    .unwrap();
    std::fs::write(
        root.join("claude-config/settings.json"),
        json!({"permissions": {"allow": ["mcp__descant", "Bash(sleep:*)"],
            "defaultMode": "default"}})
        .to_string(),
    )
    .unwrap();
    path
}

/// Codex: its home's files kept, then a low effort and the test's directories trusted. Gives
/// the files as they were.
fn codex_home(root: &Path, codex: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let codex_before: Vec<(PathBuf, Option<Vec<u8>>)> = ["config.toml", "hooks.json"]
        .iter()
        .map(|name| {
            let file = codex.join(name);
            let bytes = std::fs::read(&file).ok();
            (file, bytes)
        })
        .collect();
    let mut config = "model_reasoning_effort = \"low\"\n".to_owned();
    for trusted in ["project", "room"] {
        write!(
            config,
            "\n[projects.\"{}\"]\ntrust_level = \"trusted\"\n",
            root.join(trusted).display()
        )
        .unwrap();
    }
    std::fs::write(codex.join("config.toml"), config).unwrap();
    let _ = std::fs::remove_file(codex.join("hooks.json"));
    codex_before
}

/// The Human's own agent configuration files, as they are now.
fn humans_files() -> Vec<Option<Vec<u8>>> {
    let home = std::env::home_dir().unwrap();
    [
        ".claude/settings.json",
        ".pi/agent/settings.json",
        ".pi/agent/mcp.json",
        ".codex/config.toml",
        ".codex/hooks.json",
    ]
    .iter()
    .map(|file| std::fs::read(home.join(file)).ok())
    .collect()
}

/// The text of each mail in the batches found in `transcripts`, by the mail's id. A batch is
/// JSON within a string of a transcript's line, itself JSON, at whatever depth the agent keeps
/// it.
fn batch_texts(transcripts: &str) -> BTreeMap<u64, String> {
    let mut texts = BTreeMap::new();
    for line in transcripts.lines() {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
            batch_texts_in(&value, &mut texts);
        }
    }
    texts
}

fn batch_texts_in(value: &serde_json::Value, texts: &mut BTreeMap<u64, String>) {
    const HEAD: &str = "Mail from your team in Descant, as JSON:";
    match value {
        serde_json::Value::String(text) => {
            for (at, _) in text.match_indices(HEAD) {
                let Some(start) = text[at..].find('[') else {
                    continue;
                };
                let list = serde_json::Deserializer::from_str(&text[at + start..])
                    .into_iter::<Vec<serde_json::Value>>()
                    .next()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                for mail in list {
                    if let (Some(id), Some(body)) = (mail["mail"].as_u64(), mail["text"].as_str()) {
                        texts.insert(id, body.to_owned());
                    }
                }
            }
            if let Ok(inner) = serde_json::from_str::<serde_json::Value>(text) {
                batch_texts_in(&inner, texts);
            }
        }
        serde_json::Value::Array(values) => values.iter().for_each(|v| batch_texts_in(v, texts)),
        serde_json::Value::Object(map) => map.values().for_each(|v| batch_texts_in(v, texts)),
        _ => {}
    }
}

/// Appends to `text` every `.jsonl` file under `dir` changed since `since`.
fn jsonl_since(dir: &Path, since: SystemTime, text: &mut String) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            jsonl_since(&path, since, text);
        } else if path.extension().is_some_and(|e| e == "jsonl")
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|changed| changed >= since)
        {
            text.push_str(&std::fs::read_to_string(&path).unwrap_or_default());
        }
    }
}

fn which(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
}

/// The mails from `from` to `to`.
fn between(mails: &[Mail], from: u64, to: u64) -> Vec<&Mail> {
    mails
        .iter()
        .filter(|m| m.from == from && m.to == to)
        .collect()
}

/// Whether `status` lists mail `id` as not acknowledged.
fn unacknowledged(status: &str, id: u64) -> bool {
    status.contains(&format!("    mail {id}: "))
}

/// Whether `status` lists mail `id` as offered in an open turn.
fn offered(status: &str, id: u64) -> bool {
    status
        .lines()
        .any(|line| line.starts_with(&format!("    mail {id}: ")) && line.contains("offered"))
}

/// Whether a transcript holds a batch whose mail was given again, with its mark.
fn given_again(transcripts: &str) -> bool {
    transcripts.contains(r#"\"given_again\": true"#)
        || transcripts.contains(r#"\"given_again\":true"#)
}

/// Types `prompt` and waits until the session draws `answer`, which the prompt asks for but
/// does not hold: a word followed directly by a digit. Spaces are not compared, since an agent
/// may draw a word in pieces, as Codex drew `FOUN DED1`.
fn prompt(session: &mut Terminal, prompt: &str, answer: &str) {
    let mark = session.mark();
    session.type_line(prompt);
    let joined = |t: &str| t.split_whitespace().collect::<String>();
    assert!(
        session.wait_for(mark, TURN, |t| joined(t).contains(answer)),
        "no {answer}:\n{}",
        session.text_since(mark)
    );
}

/// The session founds `score` from its directory, as a person asks it to.
fn found(world: &World, session: &mut Terminal, score: &str) {
    prompt(
        session,
        &format!(
            "Use Descant's tools. Call found with the score {score}. Then reply with the word \
             FOUNDED followed directly by the digit 1, and end your turn."
        ),
        "FOUNDED1",
    );
    world.status_until(TURN, |s| {
        s.contains(&format!("team {score} (score {score})"))
    });
}

/// Sends `body` to the Human as worker `worker`, and gives the mail's id.
fn worker_sends(worker: &mut Mcp, body: &str, client_id: &str) -> u64 {
    let sent = worker
        .call(
            "send",
            &json!({"to": "lead", "body": body, "client_id": client_id}),
        )
        .unwrap();
    sent["mail"].as_u64().unwrap_or_else(|| panic!("{sent}"))
}

/// AC-002 for `agent`: its attended session founds `lead-peer`, the Human starts a worker of
/// each other agent, the session mails each, and each reply wakes the idle session, whose turn
/// acknowledges it. Gives the session and the workers.
fn exchange(world: &World, agent: Agent) -> (Terminal, Vec<u64>) {
    let project = world.project();
    let mut session = world.session(agent, &project);
    found(world, &mut session, "lead-peer");
    let workers: Vec<u64> = agent
        .others()
        .into_iter()
        .map(|other| world.start(&project, "peer", other))
        .collect();
    let ask = |worker: u64| {
        format!(
            "to participant {worker} the text `Using Descant's send tool, send participant 1 one \
             mail whose text is exactly PONG-{worker} and nothing else.`"
        )
    };
    session.type_line(&format!(
        "Using Descant's send tool, send two mails, each with a client_id of your own: {} and \
         {}. Then end your turn; do not wait or poll.",
        ask(workers[0]),
        ask(workers[1])
    ));
    // The replies come while the session is idle: a wake, whose text with its mark the agent
    // keeps in its transcript, starts its next turn.
    let deadline = Instant::now() + TURN;
    while !world.transcripts().contains(WAKE) {
        assert!(
            Instant::now() < deadline,
            "the session was not woken:\n{}",
            session.text_since(0)
        );
        std::thread::sleep(Duration::from_secs(3));
    }
    let mails = world.settle(|mails| {
        workers.iter().all(|&w| {
            between(mails, w, HUMAN)
                .iter()
                .any(|m| m.body.contains(&format!("PONG-{w}")))
        })
    });
    for &worker in &workers {
        assert!(
            !between(&mails, HUMAN, worker).is_empty(),
            "the session -> {worker}: {mails:#?}"
        );
    }
    let transcripts = world.transcripts();
    for &worker in &workers {
        assert!(
            transcripts.contains(&format!("PONG-{worker}")),
            "PONG-{worker} reached no turn of the session"
        );
    }
    (session, workers)
}

/// Asks the session to hold each turn that Descant gives mail in a shell `sleep`.
fn hold_turns_with_mail(session: &mut Terminal) {
    prompt(
        session,
        "For the rest of this session: each time Descant gives you mail, first run the shell \
         command `sleep 60`, then reply with the word SEEN followed by the mail's text. Now reply \
         with the word READY followed directly by the digit 3.",
        "READY3",
    );
}

/// AC-004 for Codex and pi: a turn given mail and interrupted with Escape leaves it
/// unacknowledged, and the next turn is given it again with its mark; then the session is
/// closed mid-turn, and a new session that attends the team is given it again. Gives the new
/// session.
fn interrupted_and_closed(
    world: &World,
    agent: Agent,
    mut session: Terminal,
    worker: &mut Mcp,
) -> Terminal {
    hold_turns_with_mail(&mut session);
    let held = worker_sends(
        worker,
        "INTERRUPTED-3: a mail for the next turn",
        "interrupted-3",
    );
    world.status_seen(&session, TURN, |s| offered(s, held));
    std::thread::sleep(Duration::from_secs(5));
    session.key(b"\x1b");
    std::thread::sleep(Duration::from_secs(2));
    let status = world.ok(&world.project(), &["status"]);
    assert!(
        unacknowledged(&status, held),
        "acknowledged by an interrupted turn:\n{status}"
    );
    // The session is idle with the mail pending. pi wakes it; Codex holds a wake queued after
    // an interrupt until the person's next prompt (FEAT-003 design, "Waking"), so the person
    // gives one. Either way the next turn completes and acknowledges the mail.
    if agent == Agent::Codex {
        std::thread::sleep(Duration::from_secs(10));
        session.type_line("Say OK and nothing else.");
    }
    world.status_seen(&session, TURN, |s| !unacknowledged(s, held));
    assert!(
        given_again(&world.transcripts()),
        "the mail was not given again with its mark"
    );

    let closed = worker_sends(worker, "CLOSED-5: a mail for the next session", "closed-5");
    world.status_seen(&session, TURN, |s| offered(s, closed));
    std::thread::sleep(Duration::from_secs(5));
    session.close();
    let status = world.ok(&world.project(), &["status"]);
    assert!(
        unacknowledged(&status, closed),
        "acknowledged by a closed session:\n{status}"
    );
    let mut second = world.session(agent, &world.project());
    prompt(
        &mut second,
        "Call Descant's attend tool with the team lead-peer. Then reply with the word ATTENDED \
         followed directly by the digit 4.",
        "ATTENDED4",
    );
    world.status_seen(&second, TURN, |s| !unacknowledged(s, closed));
    second
}

/// AC-005: with the daemon stopped, a session of `agent` starts and completes a turn, and its
/// tool call says the team is unreachable.
fn with_the_daemon_stopped(world: &World, agent: Agent) {
    world.ok(&world.project(), &["daemon", "stop"]);
    let mut session = world.session(agent, &world.project());
    prompt(
        &mut session,
        "Call Descant's team tool once and tell me in one line what it answered, then reply \
         with the word ANSWERED followed directly by the digit 5.",
        "ANSWERED5",
    );
    assert!(
        world.transcripts().contains("daemon_unreachable"),
        "the tool's answer did not say the daemon is unreachable"
    );
}

#[test]
fn real_an_attended_claude_code_session_exchanges_mail_with_codex_and_pi_workers() {
    let Some(world) = World::new("real_an_attended_claude_code_session") else {
        return;
    };
    let _ = exchange(&world, Agent::ClaudeCode);
}

#[test]
fn real_an_attended_codex_session_exchanges_mail_is_interrupted_and_runs_without_descant() {
    let Some(world) = World::new("real_an_attended_codex_session") else {
        return;
    };
    let (session, workers) = exchange(&world, Agent::Codex);
    let mut worker = world.as_worker(workers[0]);
    drop(interrupted_and_closed(
        &world,
        Agent::Codex,
        session,
        &mut worker,
    ));
    drop(worker);
    with_the_daemon_stopped(&world, Agent::Codex);
}

#[test]
fn real_an_attended_pi_session_exchanges_mail_is_interrupted_and_runs_without_descant() {
    let Some(world) = World::new("real_an_attended_pi_session") else {
        return;
    };
    let (session, workers) = exchange(&world, Agent::Pi);
    let mut worker = world.as_worker(workers[0]);
    drop(interrupted_and_closed(
        &world,
        Agent::Pi,
        session,
        &mut worker,
    ));
    drop(worker);
    with_the_daemon_stopped(&world, Agent::Pi);
}

/// FEAT-004/WP-014: a session of `agent` uses the work tools as the Human's participant. It
/// starts attending no team; Codex's lists the work tools already, and its call in a
/// conversation-only team is refused `work_not_allowed` (CHG-002); Claude Code's and pi's take
/// them once the session founds `lead-reviewer`, whose lead the Human is (AC-001 as written).
/// There the session creates a read-only and a writable assignment with its tools; with the
/// daemon stopped, a work tool answers `daemon_unreachable` (INV-009).
fn uses_the_work_tools(agent: Agent) {
    let Some(world) = World::new(&format!(
        "real_an_attended_{}_session_uses_the_work_tools",
        agent.name()
    )) else {
        return;
    };
    let project = world.project();
    std::fs::write(project.join("a.txt"), "one\n").unwrap();
    for args in [
        &["add", "a.txt"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            "base",
        ],
    ] {
        let git = Command::new("git")
            .args(args)
            .current_dir(&project)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap();
        assert!(git.success());
    }
    let mut session = world.session(agent, &project);
    if agent == Agent::Codex {
        found(&world, &mut session, "lead-peer");
        let mark = session.mark();
        session.type_line(
            "Call Descant's create_assignment tool once, with the outcome `Read a.txt.` and the \
             base HEAD, and tell me in one line what it answered.",
        );
        let deadline = Instant::now() + TURN;
        while !world.transcripts().contains("work_not_allowed") {
            assert!(
                Instant::now() < deadline,
                "the call in a conversation-only team was not refused `work_not_allowed`:\n{}",
                session.text_since(mark)
            );
            std::thread::sleep(Duration::from_secs(3));
        }
        std::thread::sleep(Duration::from_secs(30));
    }
    found(&world, &mut session, "lead-reviewer");
    // The assignments are what is checked, not a word the model is asked to end with: a
    // provider may fail the turn after the calls (RISK-101).
    let mark = session.mark();
    session.type_line(
        "Call Descant's create_assignment tool twice, with the base HEAD each time: once with \
         the outcome `Say what a.txt holds.`, read-only; once with the outcome `Add b.txt.`, \
         writable, with the scope `.`.",
    );
    let deadline = Instant::now() + TURN;
    loop {
        let listed = world.ok(&project, &["assignment", "list", "--team", "lead-reviewer"]);
        if listed.contains("(read-only)") && listed.contains("(writable in .)") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "{listed}\n{}",
            session.text_since(mark)
        );
        std::thread::sleep(Duration::from_secs(5));
    }
    // Its turn ends before the daemon stops.
    std::thread::sleep(Duration::from_secs(30));
    world.ok(&project, &["daemon", "stop"]);
    // The tool's answer, in the session's transcript, is what is checked: a model may end the
    // turn asking whether to start Descant rather than with a word asked for.
    let mark = session.mark();
    session.type_line(
        "Call Descant's assignments tool once and tell me in one line what it answered. Do not \
         start anything.",
    );
    let deadline = Instant::now() + TURN;
    while !world.transcripts().contains("daemon_unreachable") {
        assert!(
            Instant::now() < deadline,
            "the work tool's answer did not say the daemon is unreachable:\n{}",
            session.text_since(mark)
        );
        std::thread::sleep(Duration::from_secs(3));
    }
}

#[test]
fn real_an_attended_claude_code_session_uses_the_work_tools() {
    uses_the_work_tools(Agent::ClaudeCode);
}

#[test]
fn real_an_attended_codex_session_uses_the_work_tools() {
    uses_the_work_tools(Agent::Codex);
}

#[test]
fn real_an_attended_pi_session_uses_the_work_tools() {
    uses_the_work_tools(Agent::Pi);
}

/// AC-009: mail to the Human left pending by a team founded from the CLI is taken by the
/// Human's attended session once it attends, in a turn, and is acknowledged only when that turn
/// completes.
#[test]
fn real_mail_left_pending_for_the_human_is_taken_by_an_attended_session_turn() {
    let Some(world) = World::new("real_mail_left_pending_for_the_human") else {
        return;
    };
    let project = world.project();
    world.ok(&project, &["team", "found", "lead-peer"]);
    let peer = world.start(&project, "peer", Agent::ClaudeCode);
    world.send(
        &project,
        peer,
        "ask-pending",
        "Using Descant's send tool, send participant 1 one mail whose text is exactly PENDING-9 \
         and nothing else.",
    );
    world.mails_until(|mails| {
        between(mails, peer, HUMAN)
            .iter()
            .any(|m| m.body.contains("PENDING-9"))
    });
    let mut session = world.session(Agent::ClaudeCode, &project);
    hold_turns_with_mail(&mut session);
    let reply = world
        .mails()
        .into_iter()
        .find(|m| m.from == peer && m.to == HUMAN && m.body.contains("PENDING-9"))
        .expect("the reply to the Human");
    assert_eq!(reply.state, MailState::Recorded, "{reply:?}");
    prompt(
        &mut session,
        "Call Descant's attend tool with the team lead-peer. Then reply with the word ATTENDED \
         followed directly by the digit 4.",
        "ATTENDED4",
    );
    // A wake gives the mail to a turn, which holds it while its `sleep` runs, if the model
    // does as asked: it is offered, not acknowledged, while that turn is open, and acknowledged
    // once it completes.
    world.status_seen(&session, TURN, |s| offered(s, reply.id));
    world.status_seen(&session, TURN, |s| !unacknowledged(s, reply.id));
    assert!(world.transcripts().contains("PENDING-9"));
}

/// AC-010, "Run a conversation-only team" with the Human's attended session as the `council`
/// chair: the session founds the council in a directory that is not a repository, the Human
/// starts a member on each agent, the session sends each the decision, and each member sends
/// the chair and another member its view. The session is woken by the views and its
/// turns acknowledge them.
#[test]
fn real_an_attended_session_chairs_a_council_of_three_agents() {
    let Some(world) = World::new("real_an_attended_session_chairs_a_council") else {
        return;
    };
    let room = world.path("room");
    let mut session = world.session(Agent::ClaudeCode, &room);
    found(&world, &mut session, "council");
    let members: Vec<u64> = Agent::ALL
        .into_iter()
        .map(|agent| world.start(&room, "member", agent))
        .collect();
    let stances = [
        "yes: documentation reviewed with the code stays true",
        "no: people outside the team cannot edit a repository easily",
        "only the reference part: guides stay in the wiki",
    ];
    for (n, &me) in members.iter().enumerate() {
        let next = members[(n + 1) % members.len()];
        let mark = session.mark();
        session.type_line(&format!(
            "Using Descant's send tool, send participant {me} one mail with a client_id of your \
             own and exactly this text: `You are participant {me}, a member of a council chaired \
             by participant 1. The decision: should the project's documentation move from a \
             wiki into the repository? Your view: {stance}. Send participant 1 one mail \
             starting with VIEW: that gives your view in one sentence, and send participant \
             {next} the same mail. When a mail starting with VIEW: comes from another member, \
             answer it once: with Descant's send tool, send that member one mail starting with \
             ANSWER: in one sentence. Never answer a \
             mail starting with ANSWER:.` Then reply with the word SENT followed directly by \
             the digit {me}, and end your turn.",
            stance = stances[n],
        ));
        assert!(
            session.wait_for(mark, TURN, |t| t.contains(&format!("SENT{me}"))),
            "{}",
            session.text_since(mark)
        );
    }
    // Each member gives the chair its view, and mails the next member; whether a member
    // answers another's is the model's to choose. Only mail to the Human is read here.
    let mails = world.settle(|mails| {
        members.iter().enumerate().all(|(n, &me)| {
            let next = members[(n + 1) % members.len()];
            between(mails, me, HUMAN)
                .iter()
                .any(|m| m.body.contains("VIEW:"))
                && !between(mails, me, next).is_empty()
        })
    });
    for &me in &members {
        assert!(
            between(&mails, HUMAN, me)
                .iter()
                .all(|m| m.state == MailState::Acknowledged),
            "{mails:#?}"
        );
    }
    assert!(
        world.transcripts().contains("VIEW:"),
        "no view reached a turn of the chair's session"
    );
    let made: Vec<String> = std::fs::read_dir(&room)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(made.is_empty(), "the room holds {made:?}");
}
