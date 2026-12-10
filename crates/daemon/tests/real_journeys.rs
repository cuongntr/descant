//! The brief's journeys that Phase 1 reaches, with real pi, Claude Code and Codex workers
//! (FEAT-002/WP-024): AC-002, AC-022 and AC-023. The Human's part is played with the `descant`
//! binary, as a person would type it, and each journey is followed with `descant status`.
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
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use descant_domain::ids::MailId;
use descant_protocol::StateDir;
use descant_protocol::tools::Tool;
use descant_store::Store;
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
    body: String,
}

/// One journey's setting: a state directory, the agents' configuration, and the Human's own
/// files as they were found.
struct Journey {
    _turn: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    state: StateDir,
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

        let state = StateDir::at(root.join("state"));
        let env = vec![
            ("DESCANT_STATE_DIR", state.root().as_os_str().to_owned()),
            ("DESCANT_CONFIG_DIR", config_dir.into_os_string()),
            ("PI_CODING_AGENT_DIR", pi_dir.into_os_string()),
            ("CODEX_HOME", codex.into_os_string()),
            ("CLAUDE_CONFIG_DIR", claude_dir.into_os_string()),
            ("CLAUDE_CODE_OAUTH_TOKEN", token.into()),
        ];
        Some(Self {
            _turn: turn,
            dir,
            state,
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
    descants_words.extend(
        Tool::WORKER
            .iter()
            .map(|tool| tool.description().to_owned()),
    );
    for words in &descants_words {
        let words = words.to_lowercase();
        for unsaid in ["assignment", "lease", "working copy", "worktree"] {
            assert!(!words.contains(unsaid), "{unsaid:?} in {words}");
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
    let with_reviewer = |route: &str| {
        shipped
            .replace(
                "[roles.lead]\nmay_message = [\"peer\"]\nmay_start = [\"peer\"]",
                &format!(
                    "[roles.lead]\nmay_message = [\"peer\", \"{route}\"]\n\
                     may_start = [\"peer\", \"reviewer\"]"
                ),
            )
            .replace(
                "may_message = [\"lead\", \"peer\"]",
                "may_message = [\"lead\", \"peer\", \"reviewer\"]",
            )
            + "\n[roles.reviewer]\nmay_message = [\"lead\", \"peer\"]\npermissions = \"refuse\"\n"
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
