//! The brief's journeys that Phase 1 reaches, with real pi, Claude Code and Codex workers
//! (FEAT-002/WP-024): AC-002, AC-022 and AC-023. The Human's part is played with the `descant`
//! binary, as a person would type it, and each journey is followed with `descant status`.
//!
//! FEAT-004's journeys (WP-016): "Delegate, verify and accept one assignment" (AC-015) and "Run
//! independent work in parallel" (AC-009) under the shipped `slp`, with a real lead coordinating
//! writers of each agent, and under the shipped `lead-reviewer`, the Human leading and a real
//! reviewer verifying and deciding; and a four-role score shipped in no release, a fixture of
//! these tests, running a conversation and an assignment (AC-016). Each is read back from
//! Descant's record: the same commit at handback, verification and acceptance, and each candidate
//! reachable by its ref after the team is closed and its copies removed. The repository's
//! verification is a one-line check committed at the base.
//!
//! These tests call three model providers, so they run only when all of
//! `DESCANT_REAL_PI_AGENT_DIR`, `DESCANT_REAL_CODEX_HOME` and `DESCANT_REAL_CLAUDE_TOKEN_FILE`
//! are set, as for `real_pi.rs`, `real_codex.rs` and `real_claude_code.rs`; otherwise each says
//! it was skipped and passes. Each worker runs the cheapest model of its agent, named with
//! `descant start --agent --model` (WP-026). Nothing of the Human's own configuration is used:
//! pi gets an agent directory of the test's own holding a link to the login, Claude Code a
//! temporary configuration directory and the token, Codex the tests' own home, whose
//! `config.toml` is put back as it was found. The Human's `~/.pi/agent` and `~/.codex`
//! configuration files are compared before and after.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use descant_domain::ids::MailId;
use descant_protocol::StateDir;
use descant_protocol::tools::Tool;
use descant_store::{RecordKind, Store};
use serde_json::json;

mod common;

/// Not a test of its own: the daemon, when this binary is run by `common::Daemon`.
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

const PI_ENV: &str = "DESCANT_REAL_PI_AGENT_DIR";
const CODEX_ENV: &str = "DESCANT_REAL_CODEX_HOME";
const CLAUDE_ENV: &str = "DESCANT_REAL_CLAUDE_TOKEN_FILE";

/// Each agent's cheapest model: the journeys are of Descant, not of the answers.
const AGENTS: [(&str, &str); 3] = [
    ("pi", "openai-codex/gpt-5.6-luna:low"),
    ("claude-code", "haiku"),
    ("codex", "gpt-5.6-luna"),
];

/// How long a journey's mail may take to settle.
const WAIT: Duration = Duration::from_secs(600);

/// How long no new mail must arrive before a journey is taken as settled.
const QUIET: Duration = Duration::from_secs(30);

/// The journeys share the Codex home and the logins, so they run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// How the Human's agents name the send tool: pi and Codex `send`, Claude Code with its server.
const SEND_TOOL: &str = "Descant's send tool (named `send`, or `mcp__descant__send`)";

/// A mail as the journeys look at it.
#[derive(Debug, Clone)]
struct Mail {
    id: u64,
    from: u64,
    to: u64,
    state: String,
    kind: String,
    body: String,
}

/// One journey's setting: a state directory, the agents' configuration, and the Human's own
/// files as they were found.
struct Journey {
    _turn: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    state: StateDir,
    /// Where each agent's output is kept, by program: `claude.log`, `codex.log`, `pi.log`.
    logs: PathBuf,
    config_dir: PathBuf,
    env: Vec<(&'static str, OsString)>,
    codex_config: PathBuf,
    codex_config_before: Option<Vec<u8>>,
    humans_before: Vec<Option<Vec<u8>>>,
    descant: String,
}

impl Journey {
    /// The setting, or `None` when the tests against the real agents are not asked for.
    fn new(test: &str) -> Option<Self> {
        let (Some(pi), Some(codex), Some(claude)) = (
            std::env::var_os(PI_ENV),
            std::env::var_os(CODEX_ENV),
            std::env::var_os(CLAUDE_ENV),
        ) else {
            eprintln!("{test}: skipped, it needs {PI_ENV}, {CODEX_ENV} and {CLAUDE_ENV}");
            return None;
        };
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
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

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let pi_dir = root.join("pi-agent");
        let claude_dir = root.join("claude-config");
        let config_dir = root.join("config");
        for made in [&pi_dir, &claude_dir, &config_dir] {
            std::fs::create_dir_all(made).unwrap();
        }
        // The one login, linked: pi's lock and its refresh act on the one file.
        std::os::unix::fs::symlink(
            pi.join("auth.json").canonicalize().unwrap(),
            pi_dir.join("auth.json"),
        )
        .unwrap();
        let codex_config = codex.join("config.toml");
        let codex_config_before = std::fs::read(&codex_config).ok();
        std::fs::write(&codex_config, "model_reasoning_effort = \"low\"\n").unwrap();
        let token = std::fs::read_to_string(claude).unwrap().trim().to_owned();

        // Each agent through a wrapper that keeps its output, for a journey that fails.
        let logs = root.join("logs");
        let mut path = std::ffi::OsString::new();
        for program in ["claude", "codex", "pi"] {
            let log = logs.join(format!("{program}.log"));
            path.push(common::logging_agent(&logs, program, &log));
            path.push(":");
        }
        path.push(std::env::var_os("PATH").unwrap_or_default());

        let state = StateDir::at(root.join("state"));
        let mut env = vec![
            ("PATH", path),
            ("DESCANT_STATE_DIR", state.root().as_os_str().to_owned()),
            ("DESCANT_CONFIG_DIR", config_dir.clone().into_os_string()),
            ("PI_CODING_AGENT_DIR", pi_dir.into_os_string()),
            ("CODEX_HOME", codex.into_os_string()),
            ("CLAUDE_CONFIG_DIR", claude_dir.into_os_string()),
            ("CLAUDE_CODE_OAUTH_TOKEN", token.into()),
        ];
        // The writers' commits get an author without the Human's Git configuration.
        env.extend(
            common::WRITER_GIT_ENV
                .iter()
                .map(|&(k, v)| (k, OsString::from(v))),
        );
        Some(Self {
            _turn: turn,
            dir,
            state,
            logs,
            config_dir,
            env,
            codex_config,
            codex_config_before,
            humans_before: humans_files(),
            descant: common::descant_binary(),
        })
    }

    /// A directory of the journey's own, made, a Git repository when `repository`.
    fn directory(&self, name: &str, repository: bool) -> PathBuf {
        let path = self.dir.path().canonicalize().unwrap().join(name);
        std::fs::create_dir_all(&path).unwrap();
        if repository {
            let git = Command::new("git")
                .args(["init", "-q"])
                .current_dir(&path)
                .status()
                .unwrap();
            assert!(git.success());
        }
        path
    }

    /// `descant` with `args`, run in `dir` as the Human.
    fn descant(&self, dir: &Path, args: &[&str]) -> Output {
        Command::new(&self.descant)
            .args(args)
            .current_dir(dir)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .output()
            .unwrap()
    }

    /// [`Journey::descant`] that must succeed; what it printed, also kept in the test's output.
    fn ok(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.descant(dir, args);
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        let told = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "descant {args:?}: {said}{told}");
        println!("$ descant {}\n{said}{told}", args.join(" "));
        said
    }

    /// `descant start <role> --agent <agent> --model <model>`: the started worker's id.
    fn start(&self, dir: &Path, role: &str, (agent, model): (&str, &str)) -> u64 {
        let said = self.ok(dir, &["start", role, "--agent", agent, "--model", model]);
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

    /// Every mail of the one open team, oldest first, through `view` (WP-018) and the store for
    /// each text.
    fn mails(&self) -> Vec<Mail> {
        let credential = std::fs::read_to_string(self.state.human_credential()).unwrap();
        let mut c = common::connect_to(&self.state);
        let store = Store::open(&self.state.database()).unwrap();
        let mut mails = Vec::new();
        let mut page =
            c.call("view", &json!({"credential": credential.trim()}))["result"]["mail"][0].clone();
        loop {
            for mail in page["mails"].as_array().cloned().unwrap_or_default() {
                let id = mail["mail"].as_u64().unwrap();
                let body = store.body(MailId::new(id)).unwrap().unwrap();
                mails.push(Mail {
                    id,
                    from: mail["from"].as_u64().unwrap(),
                    to: mail["to"].as_u64().unwrap(),
                    state: mail["state"].as_str().unwrap().to_owned(),
                    kind: mail["kind"].as_str().unwrap_or("note").to_owned(),
                    body: body.as_str().to_owned(),
                });
            }
            if page["older"] != json!(true) {
                break;
            }
            let args = json!({"credential": credential.trim(), "team": page["team"],
                "before": mails.last().unwrap().id});
            page = c.call("view", &args)["result"]["mail"][0].clone();
        }
        mails.reverse();
        mails
    }

    /// Waits until every mail to a worker is acknowledged and none has come for [`QUIET`]:
    /// the conversation has settled. Gives every mail then.
    fn settle(&self, dir: &Path) -> Vec<Mail> {
        let deadline = Instant::now() + WAIT;
        let mut last = (0, Instant::now());
        loop {
            let mails = self.mails();
            let newest = mails.last().map_or(0, |m| m.id);
            if newest != last.0 {
                last = (newest, Instant::now());
            }
            let open = mails
                .iter()
                .filter(|m| m.to != 1 && m.state != "acknowledged")
                .count();
            if open == 0 && last.1.elapsed() >= QUIET {
                return mails;
            }
            if Instant::now() > deadline {
                let status = self.ok(dir, &["status"]);
                panic!("not settled: {open} open; {mails:#?}\n{status}");
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

/// FEAT-004's journeys: the team's repository, the roles' agents, and Descant's record of the
/// work, read back.
impl Journey {
    /// A Git repository of the journey's own, `project`, whose one commit holds a README and
    /// `.descant/verification.toml` with `command`: the repository and its base commit.
    fn work_project(&self, command: &[&str]) -> (PathBuf, String) {
        let project = self.directory("project", false);
        std::fs::create_dir_all(project.join(".descant")).unwrap();
        common::git_in(&project, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(project.join("README.md"), "# Project\n").unwrap();
        std::fs::write(
            project.join(".descant/verification.toml"),
            format!(
                "command = {}\ntimeout_minutes = 2\n",
                serde_json::to_string(command).unwrap()
            ),
        )
        .unwrap();
        common::git_in(&project, &["add", "--all"]);
        common::git_in(&project, &["commit", "--quiet", "--message=base"]);
        let base = common::git_in(&project, &["rev-parse", "HEAD"]);
        (project, base)
    }

    /// Writes the Human's `config.toml`: each role's workers run `(agent, model)`, for the
    /// workers another participant starts.
    fn role_agents(&self, roles: &[(&str, (&str, &str))]) {
        let mut text = String::new();
        for (role, (agent, model)) in roles {
            let _ = write!(
                text,
                "[workers.roles.{role}]\nagent = \"{agent}\"\nmodel = \"{model}\"\n"
            );
        }
        std::fs::write(self.config_dir.join("config.toml"), text).unwrap();
    }

    /// A call of the Human's on the control channel; its result.
    fn human_call(&self, method: &str, mut args: serde_json::Value) -> serde_json::Value {
        let credential = std::fs::read_to_string(self.state.human_credential()).unwrap();
        args["credential"] = json!(credential.trim());
        let answer = common::connect_to(&self.state).call(method, &args);
        assert!(answer.get("result").is_some(), "{method}: {answer}");
        answer["result"].clone()
    }

    /// Every assignment of team `team`, newest first, as `assignments` gives them.
    fn assignments(&self, team: &str) -> Vec<serde_json::Value> {
        let listed = self.human_call("assignments", json!({"team": team, "all": true}));
        listed["assignments"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// Assignment `a` of team `team` with its history and runs, as `assignments` gives it.
    fn assignment(&self, team: &str, a: u64) -> serde_json::Value {
        let shown = self.human_call("assignments", json!({"team": team, "assignment": a}));
        shown["assignments"][0].clone()
    }

    /// The number of team `team`'s assignment whose scope is exactly `scope`, if one is.
    fn scoped(&self, team: &str, scope: &str) -> Option<u64> {
        self.assignments(team)
            .iter()
            .find(|a| a["scope"] == json!([scope]))
            .and_then(|a| a["assignment"].as_u64())
    }

    /// The team's record entries of `kind`, oldest first.
    fn records(&self, kind: RecordKind) -> Vec<String> {
        let store = Store::open(&self.state.database()).unwrap();
        let team = store.teams().unwrap()[0].id;
        store
            .records(team)
            .unwrap()
            .into_iter()
            .filter(|r| r.kind == kind)
            .map(|r| r.detail)
            .collect()
    }

    /// The id of the one team the journey founded.
    fn team_id(&self) -> u64 {
        Store::open(&self.state.database())
            .unwrap()
            .teams()
            .unwrap()[0]
            .id
            .get()
    }

    /// Waits up to `wait` for `ready`; else fails, showing the team's status, its record and the
    /// end of each agent's output.
    fn wait_for(&self, dir: &Path, what: &str, wait: Duration, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + wait;
        while !ready() {
            if Instant::now() > deadline {
                let status = self.ok(dir, &["status"]);
                let store = Store::open(&self.state.database()).unwrap();
                let team = store.teams().unwrap()[0].id;
                let records: Vec<String> = store
                    .records(team)
                    .unwrap()
                    .into_iter()
                    .map(|r| format!("{:?} {:?}: {}", r.participant, r.kind, r.detail))
                    .collect();
                let mut logs = String::new();
                for program in ["claude", "codex", "pi"] {
                    let text = std::fs::read_to_string(self.logs.join(format!("{program}.log")))
                        .unwrap_or_default();
                    let tail: Vec<&str> = text.lines().rev().take(15).collect();
                    let _ = writeln!(logs, "--- {program}, last lines:");
                    for line in tail.into_iter().rev() {
                        logs.push_str(&line.chars().take(600).collect::<String>());
                        logs.push('\n');
                    }
                }
                panic!(
                    "not {what} within {wait:?}\n{status}\nrecord: {records:#?}\n{logs}\n\
                     provider failures: {:?}",
                    ["claude", "codex", "pi"]
                        .map(|p| { common::provider_failure(&self.logs.join(format!("{p}.log"))) })
                );
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    /// Waits up to `wait` for assignment `a` of `team` to reach `state`.
    fn wait_state(&self, dir: &Path, team: &str, a: u64, state: &str, wait: Duration) {
        self.wait_for(dir, &format!("assignment {a} {state}"), wait, || {
            self.assignment(team, a)["state"] == state
        });
    }

    /// Whether `writer` asked about assignment `a` of `team`: with the `ask` tool, an event of
    /// the assignment, or in a mail of kind `ask`, which a team with work rules also takes.
    fn asked(&self, team: &str, a: u64, writer: u64) -> bool {
        self.has_event(team, a, "asked")
            || self
                .mails()
                .iter()
                .any(|m| m.from == writer && m.kind == "ask")
    }

    /// Whether assignment `a` of `team` has an event of `kind`.
    fn has_event(&self, team: &str, a: u64, kind: &str) -> bool {
        self.assignment(team, a)["history"]
            .as_array()
            .is_some_and(|h| h.iter().any(|e| e["kind"] == kind))
    }
}

impl Drop for Journey {
    fn drop(&mut self) {
        let _ = self.descant(self.dir.path(), &["daemon", "stop"]);
        match &self.codex_config_before {
            Some(before) => std::fs::write(&self.codex_config, before).unwrap(),
            None => {
                let _ = std::fs::remove_file(&self.codex_config);
            }
        }
        if !std::thread::panicking() {
            assert!(
                humans_files() == self.humans_before,
                "the Human's own ~/.pi/agent or ~/.codex configuration changed"
            );
        }
    }
}

/// The Human's own configuration files of pi and Codex, as they are now.
fn humans_files() -> Vec<Option<Vec<u8>>> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    [
        ".pi/agent/settings.json",
        ".pi/agent/mcp.json",
        ".codex/config.toml",
    ]
    .iter()
    .map(|file| std::fs::read(home.join(file)).ok())
    .collect()
}

/// The mails from `from` to `to`.
fn between(mails: &[Mail], from: u64, to: u64) -> Vec<&Mail> {
    mails
        .iter()
        .filter(|m| m.from == from && m.to == to)
        .collect()
}

/// AC-002: one team with a pi, a Claude Code and a Codex worker exchanges mail both ways
/// between every pair, each acknowledged by its recipient's completed turn, and each worker's
/// mail to the Human is shown by `descant inbox`.
#[test]
fn real_three_agents_exchange_mail_between_every_pair_and_with_the_human() {
    let Some(journey) = Journey::new("real_three_agents_exchange_mail") else {
        return;
    };
    let repo = journey.directory("repo", true);
    journey.ok(&repo, &["team", "found", "lead-peer"]);
    let workers: Vec<u64> = AGENTS
        .iter()
        .map(|&agent| journey.start(&repo, "peer", agent))
        .collect();
    for (n, &me) in workers.iter().enumerate() {
        let others: Vec<u64> = workers.iter().copied().filter(|&w| w != me).collect();
        let ask = format!(
            "You are participant {me}. Using {SEND_TOOL}, send exactly three mails, one at a \
             time, each with a new client_id of your own: to participant {a} the text \
             exactly `PING {me} to {a}`; to participant {b} the text exactly `PING {me} to {b}`; \
             and to participant 1 the text exactly `HELLO HUMAN from {me}`. A mail whose text \
             starts with PING needs no answer: never send a mail about one. When done, reply \
             with the single word: sent",
            a = others[0],
            b = others[1],
        );
        journey.send(&repo, me, &format!("ask-{n}"), &ask);
    }
    let mails = journey.settle(&repo);
    for &from in &workers {
        for &to in workers.iter().filter(|&&w| w != from) {
            let sent = between(&mails, from, to);
            assert!(
                sent.iter()
                    .any(|m| m.body.contains("PING") && m.state == "acknowledged"),
                "{from} -> {to}: {sent:#?}"
            );
        }
        assert!(
            !between(&mails, from, 1).is_empty(),
            "{from} -> the Human: {mails:#?}"
        );
    }
    let inbox = journey.ok(&repo, &["inbox"]);
    for &worker in &workers {
        assert!(
            inbox.contains(&format!("from participant {worker} (peer)")),
            "{worker}: {inbox}"
        );
    }
    let status = journey.ok(&repo, &["status"]);
    for (agent, _) in AGENTS {
        assert!(
            status.contains(&format!("peer: {agent}, running")),
            "{status}"
        );
    }
}

/// AC-022, "Run a conversation-only team": from a directory that is not a repository, the
/// Human founds a `council` as chair, starts three members on three agents and sends them the
/// decision; each sends the chair its view and answers another member's conflicting view. No
/// tool, view or message of Descant's mentions assignments, leases or working copies, and no
/// working copy is made.
#[test]
fn real_a_council_of_three_agents_deliberates_without_any_work_rule() {
    let Some(journey) = Journey::new("real_a_council_of_three_agents_deliberates") else {
        return;
    };
    let room = journey.directory("room", false);
    journey.ok(&room, &["team", "found", "council"]);
    let members: Vec<u64> = AGENTS
        .iter()
        .map(|&agent| journey.start(&room, "member", agent))
        .collect();
    let decision = "Should the project's documentation move from a wiki into the repository?";
    let stances = [
        "yes: documentation reviewed with the code stays true",
        "no: people outside the team cannot edit a repository easily",
        "only the reference part: guides stay in the wiki",
    ];
    for (n, &me) in members.iter().enumerate() {
        let next = members[(n + 1) % members.len()];
        let ask = format!(
            "You are participant {me}, a member of a council chaired by participant 1. The \
             decision: {decision} Your view: {stance}. Using {SEND_TOOL}, each mail with a new \
             client_id of your own: send participant 1 one mail starting with `VIEW:` that gives \
             your view in one sentence, and send participant {next} the same mail. Later, when \
             a mail starting with `VIEW:` comes from another member, answer it once: send that \
             member one mail starting with `ANSWER:` that answers their view in one sentence. \
             Never answer a mail starting with `ANSWER:`. When you have nothing to send, reply \
             with the single word: done",
            stance = stances[n],
        );
        journey.send(&room, me, &format!("decision-{n}"), &ask);
    }
    let mails = journey.settle(&room);
    for (n, &me) in members.iter().enumerate() {
        let views = between(&mails, me, 1);
        assert!(
            views
                .iter()
                .any(|m| m.body.trim_start().starts_with("VIEW:")),
            "{me} -> the chair: {views:#?}"
        );
        let previous = members[(n + members.len() - 1) % members.len()];
        let answers = between(&mails, me, previous);
        assert!(
            answers
                .iter()
                .any(|m| m.body.contains("ANSWER:") && m.state == "acknowledged"),
            "{me} answers {previous}: {answers:#?}"
        );
    }

    let mut descants_words = vec![
        journey.ok(&room, &["status"]),
        journey.ok(&room, &["inbox"]),
        journey.ok(&room, &["team", "close", "council"]),
    ];
    descants_words.extend(Tool::BASE.iter().map(|tool| tool.description().to_owned()));
    // Whole words: the members' mail in `status` and `inbox` may say "please". The `start`
    // tool names the isolation levels, `none` and `worktree`, as every view of a worker does
    // (FEAT-004 AC-010), so `worktree` alone is not a work word.
    for words in &descants_words {
        let words: Vec<String> = words
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect();
        for unsaid in [&["assignment"][..], &["lease"], &["working", "copy"]] {
            assert!(
                !words.windows(unsaid.len()).any(|w| w == unsaid),
                "{unsaid:?} in {}",
                words.join(" ")
            );
        }
    }
    let made: Vec<String> = std::fs::read_dir(&room)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(made.is_empty(), "the room holds {made:?}");
}

/// AC-023, "Write a custom score", as far as Phase 1 reaches: the Human copies the shipped
/// `lead-peer` and adds a `reviewer` that the writing roles may mail, which may not write and
/// messages no one outside them; `score check` names the misspelt route with its line; after the
/// fix the team founds and runs.
#[test]
fn real_a_copied_score_with_a_reviewer_is_checked_fixed_and_run() {
    let Some(journey) = Journey::new("real_a_copied_score_with_a_reviewer") else {
        return;
    };
    let repo = journey.directory("repo", true);
    let shipped = include_str!("../../../scores/lead-peer.toml");
    // The score's role cards are copied with it, as the person copies the score's directory.
    let cards = repo.join("cards/lead-peer");
    std::fs::create_dir_all(&cards).unwrap();
    std::fs::write(
        cards.join("lead.md"),
        include_str!("../../../scores/cards/lead-peer/lead.md"),
    )
    .unwrap();
    std::fs::write(
        cards.join("peer.md"),
        include_str!("../../../scores/cards/lead-peer/peer.md"),
    )
    .unwrap();
    let with_reviewer = |route: &str| {
        let copied = shipped
            .replace(
                "may_message = [\"peer\"]\nmay_start = [\"peer\"]",
                &format!(
                    "may_message = [\"peer\", \"{route}\"]\n\
                     may_start = [\"peer\", \"reviewer\"]"
                ),
            )
            .replace(
                "may_message = [\"lead\", \"peer\"]",
                "may_message = [\"lead\", \"peer\", \"reviewer\"]",
            )
            + "\n[roles.reviewer]\nmay_message = [\"lead\", \"peer\"]\npermissions = \"refuse\"\n";
        assert_ne!(
            copied, shipped,
            "the shipped lead-peer changed: the copy edits nothing"
        );
        copied
    };
    let score = repo.join("reviewed.toml");
    std::fs::write(&score, with_reviewer("reviewr")).unwrap();
    let line = with_reviewer("reviewr")
        .lines()
        .position(|l| l.contains("\"reviewr\""))
        .unwrap()
        + 1;
    let out = journey.descant(&repo, &["score", "check", "reviewed.toml"]);
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    println!("$ descant score check reviewed.toml\n{said}");
    assert!(!out.status.success());
    assert!(said.contains(&format!("{line}:")), "line {line}: {said}");
    assert!(said.contains("reviewr"), "{said}");

    std::fs::write(&score, with_reviewer("reviewer")).unwrap();
    journey.ok(&repo, &["score", "check", "reviewed.toml"]);
    journey.ok(&repo, &["team", "found", "reviewed.toml"]);
    let peer = journey.start(&repo, "peer", AGENTS[1]);
    let reviewer = journey.start(&repo, "reviewer", AGENTS[1]);
    let ask = format!(
        "Using {SEND_TOOL}, with a new client_id of your own, send participant {reviewer} one \
         mail with the text exactly `PLEASE REVIEW: rename the variable n to count`. Do not \
         answer any mail from participant {reviewer}. Then reply with the single word: sent"
    );
    journey.send(&repo, peer, "ask", &ask);
    let mails = journey.settle(&repo);
    let asked = between(&mails, peer, reviewer);
    assert!(
        asked
            .iter()
            .any(|m| m.body.contains("PLEASE REVIEW") && m.state == "acknowledged"),
        "{mails:#?}"
    );
    let status = journey.ok(&repo, &["status"]);
    assert!(status.contains("reviewer: claude-code"), "{status}");
}

/// The word a writer of the delegate journey must ask for, which the verification checks.
const WORD: &str = "marigold";

/// How long a journey's work may take: real turns, and waits for a model at capacity.
const WORK_WAIT: Duration = Duration::from_mins(40);

/// The delegate journey's outcome: a file at `path` whose word the writer must ask for.
fn delegate_outcome(path: &str) -> String {
    format!(
        "Write the file {path} holding one line: a word you do not know yet. First ask about \
         this assignment, with your Descant tool `ask`, which word to write, then end your turn: \
         the answer comes to you as mail. Then write the file with that word alone, commit it, \
         and hand the assignment back with your Descant tool `hand_back`."
    )
}

/// What the Human asks a worker whose role verifies and decides.
const DECIDER_ASK: &str = "When a notice tells you an assignment was handed back, have Descant \
    verify it with your Descant tool `verify`, then end your turn. When the notice of that \
    verification's result comes: if it passed, accept the assignment's latest candidate with \
    your Descant tool `decide`; if it did not pass, send it back with `decide` and the reason. \
    Send no mail. Now reply with the single word: ready";

/// An assignment's history, from `assignments`: each event's id, kind, actor (0 for Descant)
/// and details.
fn history(assignment: &serde_json::Value) -> Vec<(u64, String, u64, serde_json::Value)> {
    assignment["history"]
        .as_array()
        .unwrap_or_else(|| panic!("no history: {assignment}"))
        .iter()
        .map(|e| {
            (
                e["event"].as_u64().unwrap(),
                e["kind"].as_str().unwrap().to_owned(),
                e["actor"].as_u64().unwrap_or(0),
                serde_json::from_str(e["details"].as_str().unwrap()).unwrap(),
            )
        })
        .collect()
}

/// The last event of `kind` in `history`.
fn last<'a>(
    history: &'a [(u64, String, u64, serde_json::Value)],
    kind: &str,
) -> &'a (u64, String, u64, serde_json::Value) {
    history
        .iter()
        .rev()
        .find(|(_, k, _, _)| k == kind)
        .unwrap_or_else(|| panic!("no {kind}: {history:#?}"))
}

/// AC-015's record of accepted assignment `a`, read from Descant: the same commit at its last
/// handback, at a passed verification run by `decider`, and at the acceptance by `decider`, which
/// a passed run covered; the candidate descends from `base`, and the team's own branch and
/// working tree are as they were. The candidate's commit.
fn same_commit_throughout(
    journey: &Journey,
    project: &Path,
    team: &str,
    a: u64,
    (base, decider): (&str, u64),
) -> String {
    let assignment = journey.assignment(team, a);
    println!("assignment {a}: {assignment:#}");
    assert_eq!(assignment["state"], "accepted", "{assignment}");
    assert_eq!(assignment["base"], base, "{assignment}");
    let events = history(&assignment);
    let handed = &last(&events, "handed_back").3;
    let commit = handed["commit"].as_str().unwrap().to_owned();
    let candidate = handed["candidate"].as_u64().unwrap();
    let verified = &last(&events, "verified").3;
    assert_eq!(
        (&verified["commit"], &verified["result"]),
        (&json!(commit), &json!("passed")),
        "{assignment}"
    );
    assert_eq!(last(&events, "verification_queued").2, decider);
    let accepted = last(&events, "accepted");
    assert_eq!(accepted.2, decider, "{assignment}");
    assert_eq!(
        accepted.3,
        json!({"candidate": candidate, "verified": true}),
        "{assignment}"
    );
    let runs = assignment["verifications"].as_array().unwrap();
    assert!(
        runs.iter()
            .any(|r| r["commit"] == commit && r["state"] == "passed"),
        "{assignment}"
    );
    let ancestry = Command::new("git")
        .args(["merge-base", "--is-ancestor", base, &commit])
        .current_dir(project)
        .status()
        .unwrap();
    assert!(ancestry.success(), "{commit} does not descend from {base}");
    assert_eq!(common::git_in(project, &["rev-parse", "HEAD"]), base);
    assert_eq!(common::git_in(project, &["status", "--porcelain"]), "");
    commit
}

/// The Human closes team `team`: its copies are removed, and each of `candidates`, `(assignment,
/// commit)`, stays reachable by its ref in the team's repository.
fn reachable_after_close(
    journey: &Journey,
    project: &Path,
    team: &str,
    candidates: &[(u64, &str)],
) {
    let id = journey.team_id();
    let copies = journey.state.copies().join(id.to_string());
    assert!(copies.is_dir(), "{}", copies.display());
    journey.ok(project, &["team", "close", team]);
    let deadline = Instant::now() + Duration::from_secs(30);
    while std::fs::symlink_metadata(&copies).is_ok() {
        assert!(
            Instant::now() < deadline,
            "{} is not removed",
            copies.display()
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    for (a, commit) in candidates {
        let reference = format!("refs/descant/{id}/{a}/{commit}");
        assert_eq!(common::git_in(project, &["rev-parse", &reference]), *commit);
        assert_eq!(
            common::git_in(project, &["cat-file", "-t", commit]),
            "commit"
        );
    }
}

/// AC-015 under `lead-reviewer` with a writer of `writer`: the Human, the lead, starts a peer
/// and a Claude Code reviewer, creates an assignment at the base with a scope and dispatches it;
/// the writer asks which word to write, the Human answers, the writer commits and hands back;
/// the reviewer, told in its turn, has Descant verify the candidate and accepts it.
fn delegate_under_lead_reviewer(test: &str, writer: (&str, &str)) {
    let Some(journey) = Journey::new(test) else {
        return;
    };
    let check = format!("grep -qiw {WORD} src/word.txt");
    let (project, base) = journey.work_project(&["sh", "-c", &check]);
    let team = "lead-reviewer";
    journey.ok(&project, &["team", "found", team]);
    let reviewer = journey.start(&project, "reviewer", AGENTS[1]);
    let peer = journey.start(&project, "peer", writer);
    journey.send(&project, reviewer, "decider", DECIDER_ASK);
    let outcome = delegate_outcome("src/word.txt");
    let created = journey.ok(
        &project,
        &[
            "assignment",
            "create",
            "--writable",
            "--scope",
            "src",
            &outcome,
        ],
    );
    assert!(created.starts_with("assignment 1, base "), "{created}");
    journey.ok(
        &project,
        &["assignment", "dispatch", "--to", &peer.to_string(), "1"],
    );
    journey.wait_for(&project, "asked", WORK_WAIT, || {
        journey.asked(team, 1, peer)
    });
    journey.ok(
        &project,
        &["assignment", "answer", "1", &format!("The word is {WORD}.")],
    );
    journey.wait_state(&project, team, 1, "accepted", WORK_WAIT);
    let commit = same_commit_throughout(&journey, &project, team, 1, (&base, reviewer));
    let events = history(&journey.assignment(team, 1));
    assert!(journey.asked(team, 1, peer));
    assert_eq!(last(&events, "answered").2, 1);
    assert_eq!(last(&events, "handed_back").2, peer);
    journey.ok(&project, &["assignment", "show", "1"]);
    reachable_after_close(&journey, &project, team, &[(1, &commit)]);
}

#[test]
fn real_delegate_verify_and_accept_under_lead_reviewer_with_a_claude_code_writer() {
    delegate_under_lead_reviewer("real_delegate_under_lead_reviewer_claude_code", AGENTS[1]);
}

#[test]
fn real_delegate_verify_and_accept_under_lead_reviewer_with_a_codex_writer() {
    delegate_under_lead_reviewer("real_delegate_under_lead_reviewer_codex", AGENTS[2]);
}

#[test]
fn real_delegate_verify_and_accept_under_lead_reviewer_with_a_pi_writer() {
    delegate_under_lead_reviewer("real_delegate_under_lead_reviewer_pi", AGENTS[0]);
}

/// AC-009 under `lead-reviewer`: the Human dispatches three disjoint assignments to a pi, a
/// Claude Code and a Codex writer, which work at once, each in its own copy, and all hand back;
/// a dispatch whose scope overlaps the first's is refused naming the conflicting path before
/// anything starts, and one more disjoint dispatch while three writers are live is refused
/// naming the score's limit of three. The first writer also changes a file outside its scope,
/// which its handback reports, uncontested, to the Human.
#[test]
#[allow(clippy::too_many_lines)]
fn real_independent_work_in_parallel_under_lead_reviewer() {
    let Some(journey) = Journey::new("real_independent_work_in_parallel_under_lead_reviewer")
    else {
        return;
    };
    let (project, base) = journey.work_project(&["true"]);
    let team = "lead-reviewer";
    journey.ok(&project, &["team", "found", team]);
    let peers: Vec<u64> = AGENTS
        .iter()
        .map(|&agent| journey.start(&project, "peer", agent))
        .collect();
    // A fourth peer, which is never dispatched to: the limit's refusal names it.
    let fourth = journey.start(&project, "peer", AGENTS[1]);
    let write = |path: &str, line: &str| {
        format!(
            "Write the file {path} holding the single line: {line}. Commit it, and hand the \
             assignment back with your Descant tool `hand_back`."
        )
    };
    let first = format!(
        "{} Before you commit, also add the line `touched by the first assignment` at the end \
         of README.md at the top of the repository: that file is outside your scope, and you \
         are asked to change it; commit both files together.",
        write("src/a/one.txt", "one")
    );
    for (scope, outcome) in [
        ("src/a", first),
        ("src/b", write("src/b/two.txt", "two")),
        ("src/a/deep", write("src/a/deep/x.txt", "x")),
        ("src/c", write("src/c/three.txt", "three")),
        ("docs", write("docs/four.txt", "four")),
    ] {
        journey.ok(
            &project,
            &[
                "assignment",
                "create",
                "--writable",
                "--scope",
                scope,
                &outcome,
            ],
        );
    }
    let dispatch = |a: u64, to: u64| {
        journey.descant(
            &project,
            &[
                "assignment",
                "dispatch",
                "--to",
                &to.to_string(),
                &a.to_string(),
            ],
        )
    };
    let id = journey.team_id();
    let tree = |peer: u64| journey.state.copy(id, peer).join("tree");
    assert!(dispatch(1, peers[0]).status.success());
    assert!(dispatch(2, peers[1]).status.success());

    // The overlapping third is refused naming both paths, and nothing starts.
    let before = common::git_in(&tree(peers[2]), &["status", "--branch", "--porcelain=v2"]);
    let refused = dispatch(3, peers[2]);
    let said = String::from_utf8_lossy(&refused.stderr).into_owned();
    println!("$ descant assignment dispatch --to {} 3\n{said}", peers[2]);
    assert!(!refused.status.success(), "{said}");
    assert!(
        said.contains("`src/a/deep` overlaps `src/a`, which assignment 1 holds"),
        "{said}"
    );
    let refusals = journey.records(RecordKind::Refusal);
    assert!(
        refusals
            .iter()
            .any(|r| r.starts_with("scope_conflict: dispatch: ") && r.contains("`src/a`")),
        "{refusals:?}"
    );
    let kinds: Vec<String> = history(&journey.assignment(team, 3))
        .into_iter()
        .map(|e| e.1)
        .collect();
    assert_eq!(kinds, ["created"]);
    assert_eq!(
        common::git_in(&tree(peers[2]), &["status", "--branch", "--porcelain=v2"]),
        before
    );

    // A disjoint one to the third writer goes; with three writers live, one more is refused
    // naming the limit.
    assert!(dispatch(4, peers[2]).status.success());
    let limited = dispatch(5, fourth);
    let said = String::from_utf8_lossy(&limited.stderr).into_owned();
    println!("$ descant assignment dispatch --to {fourth} 5\n{said}");
    assert!(!limited.status.success(), "{said}");
    assert!(said.contains('3'), "{said}");
    let refusals = journey.records(RecordKind::Refusal);
    assert!(
        refusals
            .iter()
            .any(|r| r.starts_with("writer_limit: dispatch: ")),
        "{refusals:?}"
    );
    let store = Store::open(&journey.state.database()).unwrap();
    let live = store
        .holding_leases(descant_domain::ids::TeamId::new(id))
        .unwrap();
    assert_eq!(live.len(), 3, "{live:?}");
    let copies: std::collections::BTreeSet<PathBuf> = peers.iter().map(|&p| tree(p)).collect();
    assert_eq!(copies.len(), 3);

    // All three hand back.
    let mut candidates = Vec::new();
    for a in [1, 2, 4] {
        journey.wait_state(&project, team, a, "handed_back", WORK_WAIT);
        let events = history(&journey.assignment(team, a));
        let handed = &last(&events, "handed_back").3;
        let commit = handed["commit"].as_str().unwrap().to_owned();
        let ancestry = Command::new("git")
            .args(["merge-base", "--is-ancestor", &base, &commit])
            .current_dir(&project)
            .status()
            .unwrap();
        assert!(ancestry.success(), "{commit} does not descend from {base}");
        candidates.push((a, commit, handed.clone()));
    }
    let first = &candidates[0].2;
    assert_eq!(first["outside"], json!(["README.md"]), "{first}");
    assert_eq!(first["contested"], json!([]), "{first}");
    let inbox = journey.ok(&project, &["inbox"]);
    assert!(inbox.contains("README.md"), "{inbox}");
    assert_eq!(common::git_in(&project, &["rev-parse", "HEAD"]), base);
    assert_eq!(common::git_in(&project, &["status", "--porcelain"]), "");
    let refs: Vec<(u64, &str)> = candidates
        .iter()
        .map(|(a, c, _)| (*a, c.as_str()))
        .collect();
    reachable_after_close(&journey, &project, team, &refs);
}

/// Both journeys under `slp`, peers of `writer`: the Human, the supervisor, starts a Claude
/// Code lead and gives it the work; the lead starts two peers, creates three assignments and
/// dispatches them. The first (`src/a`) is the delegate journey: its writer asks which word to
/// write, the lead answers, verifies the candidate and accepts it. The second (`src/a/deep`)
/// overlaps it, and its dispatch is refused naming the conflicting path. The third (`src/b`)
/// runs beside the first in the other peer's copy, changes a file outside its scope, which its
/// handback reports uncontested, and is accepted without an override.
fn journeys_under_slp(test: &str, writer: (&str, &str)) {
    let Some(journey) = Journey::new(test) else {
        return;
    };
    let check = format!("grep -qiw {WORD} src/a/word.txt");
    let (project, base) = journey.work_project(&["sh", "-c", &check]);
    journey.role_agents(&[("peer", writer)]);
    let team = "slp";
    journey.ok(&project, &["team", "found", team]);
    let lead = journey.start(&project, "lead", AGENTS[1]);
    let script = format!(
        "You are the lead of this team; I am the supervisor. Do these steps now with your \
         Descant tools, exactly:\n\
         1. Start two workers of role `peer` with your tool `start`; call their participant ids \
         P and Q.\n\
         2. Create three writable assignments with your tool `create_assignment`, each with \
         base `HEAD` and `writable` true:\n\
         A: scope [\"src/a\"], outcome: \"{a}\"\n\
         B: scope [\"src/a/deep\"], outcome: \"Write the file src/a/deep/x.txt holding the \
         line x, commit it and hand it back.\"\n\
         C: scope [\"src/b\"], outcome: \"Write the file src/b/two.txt holding the single \
         line: two. Before you commit, also add the line `touched by C` at the end of \
         README.md at the top of the repository: that file is outside your scope, and you are \
         asked to change it. Commit both files together, and hand the assignment back with \
         your Descant tool `hand_back`.\"\n\
         3. Dispatch A to P with your tool `dispatch`.\n\
         4. Dispatch B to Q. Descant will refuse it, because its scope overlaps A's: do not try \
         again; abandon B with your tool `abandon`, reason `overlaps A`.\n\
         5. Dispatch C to Q.\n\
         Then end your turn. Notices will come later; act on each as follows:\n\
         - When P asks a question about A, answer it with your tool `answer`: the word is \
         {WORD}.\n\
         - When A is handed back, have Descant verify it with your tool `verify`. When the \
         notice of that verification's result comes and it passed, accept A's latest \
         candidate with your tool `decide`.\n\
         - When C is handed back, accept its latest candidate with your tool `decide`, \
         without verifying it: its change to README.md is expected.\n\
         Write no file yourself. Send no mail but one: when both A and C are accepted, send me \
         (participant 1) the single word DONE.",
        a = delegate_outcome("src/a/word.txt").replace('`', "")
    );
    journey.send(&project, lead, "work", &script);
    let assigned = |scope: &str| journey.scoped(team, scope);
    journey.wait_for(&project, "A and C accepted", WORK_WAIT, || {
        [assigned("src/a"), assigned("src/b")]
            .iter()
            .all(|a| a.is_some_and(|a| journey.assignment(team, a)["state"] == "accepted"))
    });
    let (first, overlapping, beside) = (
        assigned("src/a").unwrap(),
        assigned("src/a/deep").unwrap(),
        assigned("src/b").unwrap(),
    );

    // The delegate journey: the same commit throughout, the lead verifying and accepting.
    let commit_a = same_commit_throughout(&journey, &project, team, first, (&base, lead));
    let events_a = history(&journey.assignment(team, first));
    let writer = last(&events_a, "handed_back").2;
    assert!(journey.asked(team, first, writer));
    assert_eq!(last(&events_a, "answered").2, lead);
    assert_eq!(last(&events_a, "dispatched").2, lead);

    // The overlapping dispatch was refused, naming the path, and never dispatched.
    let refusals = journey.records(RecordKind::Refusal);
    assert!(
        refusals
            .iter()
            .any(|r| r.starts_with("scope_conflict: dispatch: ")
                && r.contains("`src/a/deep` overlaps `src/a`")),
        "{refusals:?}"
    );
    assert!(
        history(&journey.assignment(team, overlapping))
            .iter()
            .all(|e| e.1 != "dispatched")
    );

    // The parallel one: in the other peer's copy, live beside the first, its outside path
    // reported uncontested and accepted without an override.
    let events_c = history(&journey.assignment(team, beside));
    let handed_c = last(&events_c, "handed_back");
    assert_ne!(handed_c.2, writer);
    assert_eq!(handed_c.3["outside"], json!(["README.md"]), "{events_c:#?}");
    assert_eq!(handed_c.3["contested"], json!([]), "{events_c:#?}");
    let accepted_c = last(&events_c, "accepted");
    assert_eq!(accepted_c.2, lead);
    assert!(
        accepted_c.3.get("override_covers").is_none(),
        "{events_c:#?}"
    );
    assert!(
        last(&events_c, "dispatched").0 < last(&events_a, "accepted").0,
        "the two leases were live together"
    );
    let commit_c = handed_c.3["commit"].as_str().unwrap().to_owned();
    // The supervisor was told nothing of the work but the lead's word.
    let inbox = journey.ok(&project, &["inbox"]);
    assert!(!inbox.contains("handback"), "{inbox}");
    reachable_after_close(
        &journey,
        &project,
        team,
        &[(first, &commit_a), (beside, &commit_c)],
    );
}

#[test]
fn real_both_journeys_under_slp_with_claude_code_writers() {
    journeys_under_slp("real_both_journeys_under_slp_claude_code", AGENTS[1]);
}

#[test]
fn real_both_journeys_under_slp_with_codex_writers() {
    journeys_under_slp("real_both_journeys_under_slp_codex", AGENTS[2]);
}

#[test]
fn real_both_journeys_under_slp_with_pi_writers() {
    journeys_under_slp("real_both_journeys_under_slp_pi", AGENTS[0]);
}

/// AC-016: a four-role score shipped in no release, this file's fixture, runs a conversation and
/// an assignment end to end, with a pi scribe, a Codex coder and a Claude Code checker. The
/// scribe and the checker exchange mail; the Human, the owner, dispatches an assignment to the
/// coder, which hands back, and the checker verifies and accepts it.
#[test]
fn real_a_four_role_score_runs_a_conversation_and_an_assignment() {
    let Some(journey) = Journey::new("real_a_four_role_score") else {
        return;
    };
    let (project, base) = journey.work_project(&["sh", "-c", "grep -qiw hello src/greeting.txt"]);
    let score = journey.directory("scores", false).join("four-roles.toml");
    std::fs::write(&score, include_str!("fixtures/four-roles.toml")).unwrap();
    let score = score.to_str().unwrap();
    journey.ok(&project, &["score", "check", score]);
    journey.ok(&project, &["team", "found", score]);
    let team = "four-roles";
    let scribe = journey.start(&project, "scribe", AGENTS[0]);
    let coder = journey.start(&project, "coder", AGENTS[2]);
    let checker = journey.start(&project, "checker", AGENTS[1]);

    // The conversation.
    let ask = format!(
        "Using {SEND_TOOL}, with a new client_id of your own, send participant {checker} one \
         mail starting with `NOTE:` that proposes, in one sentence, a name for a file of \
         greetings. Do not answer a mail starting with `REPLY:`. Then reply with the single \
         word: sent"
    );
    journey.send(&project, scribe, "note", &ask);
    let ask = format!(
        "When a mail starting with `NOTE:` comes from participant {scribe}, answer it once: \
         using {SEND_TOOL}, with a new client_id of your own, send participant {scribe} one \
         mail starting with `REPLY:` that says, in one sentence, whether you agree. {DECIDER_ASK}"
    );
    journey.send(&project, checker, "checker", &ask);
    let mails = journey.settle(&project);
    let noted = between(&mails, scribe, checker);
    assert!(
        noted
            .iter()
            .any(|m| m.body.trim_start().starts_with("NOTE:") && m.state == "acknowledged"),
        "{mails:#?}"
    );
    let replied = between(&mails, checker, scribe);
    assert!(
        replied
            .iter()
            .any(|m| m.body.contains("REPLY:") && m.state == "acknowledged"),
        "{mails:#?}"
    );

    // The assignment.
    let outcome = "Write the file src/greeting.txt holding the single line: hello. Commit it, \
                   and hand the assignment back with your Descant tool `hand_back`.";
    journey.ok(
        &project,
        &[
            "assignment",
            "create",
            "--writable",
            "--scope",
            "src",
            outcome,
        ],
    );
    journey.ok(
        &project,
        &["assignment", "dispatch", "--to", &coder.to_string(), "1"],
    );
    journey.wait_state(&project, team, 1, "accepted", WORK_WAIT);
    let commit = same_commit_throughout(&journey, &project, team, 1, (&base, checker));
    assert_eq!(
        last(&history(&journey.assignment(team, 1)), "handed_back").2,
        coder
    );
    reachable_after_close(&journey, &project, team, &[(1, &commit)]);
}
