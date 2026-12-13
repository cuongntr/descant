//! The real Codex as a worker (FEAT-002/WP-023): AC-003, AC-005, AC-006, AC-019's `health` row,
//! AC-024 and AC-025 for Codex, and a Codex and a Claude Code worker exchanging mail; and a Codex
//! worker beside `descant setup` (FEAT-003/WP-009, INV-008).
//!
//! These tests call the model provider, so they run only when `DESCANT_REAL_CODEX_HOME` names a
//! Codex home of the tests' own, logged in once with
//! `CODEX_HOME=<dir> codex login --device-auth`; otherwise each says it was skipped and passes.
//! That home stands for the Human's `~/.codex`: each test writes its `config.toml`, with
//! sentinels, and the tests take it one at a time. The Human's own `~/.codex` is never used;
//! its `config.toml` is compared before and after each test. The exchange with Claude Code also
//! needs `DESCANT_REAL_CLAUDE_TOKEN_FILE` (see `real_claude_code.rs`).
//!
//! Workers reach Descant's tools through the `descant` binary built beside this test, since the
//! daemon here runs inside the test binary.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use descant_domain::ids::{MailId, ParticipantId};
use descant_domain::mail::MailState;
use descant_protocol::tools::Tool;
use descant_protocol::{Refusal, StateDir};
use descant_store::{RecordKind, Store};
use serde_json::{Value, json};

mod common;

use common::{Connection, Daemon, plan_roles};

/// Not a test of its own: the daemon, when this binary is run by [`Daemon::start_real`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

const HOME_ENV: &str = "DESCANT_REAL_CODEX_HOME";
const CLAUDE_TOKEN_ENV: &str = "DESCANT_REAL_CLAUDE_TOKEN_FILE";

/// The model the workers run, at the low reasoning effort the home's `config.toml` sets: the
/// tests are of Descant, not of the answers.
const MODEL: &str = "gpt-5.6-luna";

/// How long a real turn may take.
const TURN_WAIT: Duration = Duration::from_secs(240);

/// One role that refuses permissions, one that allows them, and one for Claude Code.
const SCORE: &str = "descant_score = 1\nfounder = \"lead\"\n\
    [roles.lead]\nmay_message = [\"refuser\", \"allower\", \"claude\"]\n\
    may_start = [\"refuser\", \"allower\", \"claude\"]\n\
    [roles.refuser]\nmay_message = [\"lead\", \"claude\"]\n\
    [roles.allower]\nmay_message = [\"lead\"]\npermissions = \"allow\"\n\
    [roles.claude]\nmay_message = [\"lead\", \"refuser\"]\n";

/// The tests share one Codex home, so they run one at a time.
static HOME: Mutex<()> = Mutex::new(());

/// A state directory, a Git repository for the team to run in, the Codex home, and the
/// directory its sentinels would leave their marks in.
struct Real {
    _home: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    state: StateDir,
    project: PathBuf,
    home: PathBuf,
    marks: PathBuf,
    /// The `descant` binary workers run as their MCP server.
    descant: String,
    /// The Human's own `~/.codex/config.toml` as the test began, to compare at its end.
    humans: Option<Vec<u8>>,
}

impl Real {
    /// The setting, or `None` when the tests against the real agent are not asked for.
    fn new(test: &str) -> Option<Self> {
        let Some(home) = std::env::var_os(HOME_ENV) else {
            eprintln!("{test}: skipped, {HOME_ENV} is not set");
            return None;
        };
        let guard = HOME.lock().unwrap_or_else(PoisonError::into_inner);
        let home = PathBuf::from(home).canonicalize().unwrap();
        assert!(
            home.join("auth.json").exists(),
            "{HOME_ENV}: no login in {}; run `CODEX_HOME={} codex login --device-auth`",
            home.display(),
            home.display()
        );
        assert_ne!(
            Some(home.clone()),
            humans_home().and_then(|h| h.canonicalize().ok()),
            "{HOME_ENV} must not be the Human's own ~/.codex"
        );
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (project, marks) = configure(&root, &home);
        Some(Self {
            _home: guard,
            state: StateDir::at(root.join("state")),
            dir,
            project,
            home,
            marks,
            descant: common::descant_binary(),
            humans: humans_config(),
        })
    }

    /// A daemon whose Codex workers run with this home and `descant` as their MCP server; its
    /// Claude Code workers with the token in `claude_token`, when given.
    fn daemon(&self, descant: &str, claude: Option<(&str, &Path)>) -> Daemon {
        plan_roles(
            &self.state,
            &[
                ("refuser", &format!("codex:{MODEL}")),
                ("allower", &format!("codex:{MODEL}")),
                ("claude", "haiku"),
            ],
        );
        let home = self.home.to_str().unwrap();
        let mut env = vec![("CODEX_HOME", home), ("DESCANT_TEST_DESCANT", descant)];
        if let Some((token, config)) = claude {
            env.push(("CLAUDE_CODE_OAUTH_TOKEN", token));
            env.push(("CLAUDE_CONFIG_DIR", config.to_str().unwrap()));
        }
        Daemon::start_real(&self.state, &env)
    }

    fn store(&self) -> Store {
        Store::open(&self.state.database()).unwrap()
    }

    fn records(&self, kind: RecordKind) -> Vec<String> {
        let store = self.store();
        let team = store.teams().unwrap()[0].id;
        store
            .records(team)
            .unwrap()
            .into_iter()
            .filter(|r| r.kind == kind)
            .map(|r| r.detail)
            .collect()
    }

    fn all_records(&self) -> Vec<(RecordKind, String)> {
        let store = self.store();
        let team = store.teams().unwrap()[0].id;
        store
            .records(team)
            .unwrap()
            .into_iter()
            .map(|r| (r.kind, r.detail))
            .collect()
    }

    /// Waits until mail `id` is acknowledged by a completed turn, and returns the worker whose
    /// turn it was.
    fn wait_acknowledged(&self, id: u64) -> ParticipantId {
        let deadline = Instant::now() + TURN_WAIT;
        loop {
            let store = self.store();
            let row = store.mail(MailId::new(id)).unwrap().unwrap().row();
            if let MailState::Acknowledged(turn) = row.state {
                let (worker, _) = store.turn(turn).unwrap().unwrap();
                return worker;
            }
            assert!(
                Instant::now() < deadline,
                "mail {id} not acknowledged: {row:?}; stops: {:?}",
                self.records(RecordKind::Stop)
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// The marks the sentinels left.
    fn marks(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.marks)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// The Human's own `~/.codex/config.toml` is as the test found it.
    fn humans_config_unchanged(&self) {
        assert!(
            humans_config() == self.humans,
            "the Human's own ~/.codex/config.toml changed"
        );
    }
}

/// The Human's own Codex home.
fn humans_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex"))
}

fn humans_config() -> Option<Vec<u8>> {
    std::fs::read(humans_home()?.join("config.toml")).ok()
}

/// Writes the Human's configuration as the tests have it: in the home's `config.toml` the low
/// reasoning effort and a sentinel MCP server, beside it a `hooks.json` with sentinel hooks, and
/// in a Git repository under `root` a project `.codex/` with a sentinel MCP server and sentinel
/// hooks of its own, the project trusted so that Codex reads it. Each sentinel leaves a mark when it runs. Returns the repository and the marks
/// directory.
fn configure(root: &Path, home: &Path) -> (PathBuf, PathBuf) {
    let project = root.join("project");
    let marks = root.join("marks");
    for dir in [&project, &marks, &project.join(".codex")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&project)
        .status()
        .unwrap();
    assert!(git.success());
    let server = |who: &str| {
        format!(
            "[mcp_servers.{who}-sentinel]\ncommand = \"sh\"\n\
             args = [\"-c\", \"touch {marks}/{who}-mcp; exec sleep 600\"]\n",
            marks = marks.display()
        )
    };
    let user = format!(
        "model_reasoning_effort = \"low\"\n\n[projects.\"{project}\"]\ntrust_level = \"trusted\"\n\n{}",
        server("user"),
        project = project.display()
    );
    // Hooks run only once trusted by hash; `codex exec --dangerously-bypass-hook-trust` runs
    // them without, which the control does to show they are in effect.
    let hooks = |who: &str| {
        let hook = |event: &str| {
            json!([{"hooks": [{"type": "command",
                "command": format!("touch {}/{who}-hook-{event}", marks.display())}]}])
        };
        let events = ["SessionStart", "UserPromptSubmit", "PreToolUse", "Stop"];
        let hooks: serde_json::Map<String, Value> =
            events.iter().map(|e| ((*e).to_owned(), hook(e))).collect();
        json!({ "hooks": hooks }).to_string()
    };
    std::fs::write(home.join("config.toml"), user).unwrap();
    std::fs::write(home.join("hooks.json"), hooks("user")).unwrap();
    std::fs::write(project.join(".codex/config.toml"), server("project")).unwrap();
    std::fs::write(project.join(".codex/hooks.json"), hooks("project")).unwrap();
    (project, marks)
}

/// Every key path of a TOML document with its value, as text.
fn keys(text: &str) -> BTreeMap<String, String> {
    fn walk(prefix: &str, item: &toml_edit::Item, out: &mut BTreeMap<String, String>) {
        if let Some(table) = item.as_table_like() {
            for (key, value) in table.iter() {
                walk(&format!("{prefix}[{key:?}]"), value, out);
            }
        } else {
            let value = item.to_string();
            out.insert(prefix.to_owned(), value.trim().to_owned());
        }
    }
    let document: toml_edit::DocumentMut = text.parse().unwrap();
    let mut out = BTreeMap::new();
    walk("", document.as_item(), &mut out);
    out
}

/// The Human's calls in the team.
struct Human {
    credential: String,
}

impl Human {
    fn found(c: &mut Connection, daemon: &Daemon, project: &Path) -> Self {
        let credential = daemon.human_credential();
        let answer = c.call(
            "team.found",
            &json!({"credential": credential, "score": "real", "score_text": SCORE,
                "directory": project, "name": "real"}),
        );
        assert_eq!(answer["result"]["team"], "real", "{answer}");
        Self { credential }
    }

    fn params(&self, mut args: Value) -> Value {
        args["credential"] = json!(self.credential);
        args["team"] = json!("real");
        args
    }

    fn start(&self, c: &mut Connection, role: &str) -> u64 {
        let answer = c.call("start", &self.params(json!({"role": role})));
        answer["result"]["participant"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }

    fn send(&self, c: &mut Connection, to: u64, client_id: &str, body: &str) -> u64 {
        let args = json!({"to": to.to_string(), "client_id": client_id, "body": body});
        let answer = c.call("send", &self.params(args));
        answer["result"]["mail"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }

    fn codex_row(&self, c: &mut Connection) -> Value {
        let answer = c.call("health", &json!({"credential": self.credential}));
        answer["result"]["agents"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["agent"] == "codex"))
            .cloned()
            .unwrap_or_else(|| panic!("no codex row: {answer}"))
    }
}

/// D-001 early check 1 with Codex, AC-019's `health` row and AC-025: a Codex worker started by
/// `start` completes a turn on the Human's mail, which is acknowledged by that turn; `health`
/// shows the installed version and no problem, so its session started with sub-agents off and
/// used none; with sentinel hooks and MCP servers in the home and in the repository's
/// `.codex/`, none ran, though each runs in a `codex exec` that does not keep them out; every
/// key of the home's `config.toml` keeps its value and none is added (the team's directory is
/// trusted from the start, as Codex would add it), and the hook files and the project's
/// `config.toml` are unchanged.
#[test]
fn a_real_codex_worker_completes_a_turn_and_runs_none_of_the_humans_configuration() {
    let Some(real) = Real::new("a_real_codex_worker_completes_a_turn") else {
        return;
    };
    // Not kept out, every sentinel runs: the hooks once their trust is waived.
    let control = Command::new("codex")
        .args([
            "exec",
            "--skip-git-repo-check",
            "--dangerously-bypass-hook-trust",
        ])
        .args(["-m", MODEL])
        .arg("Reply with the single word: ok")
        .current_dir(&real.project)
        .env("CODEX_HOME", &real.home)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(control.status.success(), "{control:?}");
    assert_eq!(
        real.marks(),
        [
            "project-hook-SessionStart",
            "project-hook-Stop",
            "project-hook-UserPromptSubmit",
            "project-mcp",
            "user-hook-SessionStart",
            "user-hook-Stop",
            "user-hook-UserPromptSubmit",
            "user-mcp",
        ],
        "the control run"
    );
    for mark in real.marks() {
        std::fs::remove_file(real.marks.join(mark)).unwrap();
    }

    let before = std::fs::read_to_string(real.home.join("config.toml")).unwrap();
    let unchanged = [
        real.home.join("hooks.json"),
        real.project.join(".codex/config.toml"),
        real.project.join(".codex/hooks.json"),
    ];
    let unchanged_before: Vec<Vec<u8>> = unchanged
        .iter()
        .map(|f| std::fs::read(f).unwrap())
        .collect();
    let daemon = real.daemon(&real.descant, None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let mail = human.send(&mut c, worker, "1", "Reply with the single word: ok");
    assert_eq!(real.wait_acknowledged(mail).get(), worker);
    let row = human.codex_row(&mut c);
    assert!(row["version"].is_string(), "{row}");
    assert!(
        row["standing"] == "tested" || row["standing"] == "untested",
        "{row}"
    );
    assert_eq!(row["problem"], Value::Null, "{row}");
    drop(c);
    drop(daemon);

    assert_eq!(real.marks(), Vec::<String>::new(), "sentinels that ran");
    let after = std::fs::read_to_string(real.home.join("config.toml")).unwrap();
    let (before, after) = (keys(&before), keys(&after));
    let changed: Vec<&String> = before
        .iter()
        .filter(|(key, value)| after.get(*key) != Some(value))
        .map(|(key, _)| key)
        .collect();
    let added: Vec<&String> = after.keys().filter(|k| !before.contains_key(*k)).collect();
    assert!(
        changed.is_empty() && added.is_empty(),
        "config.toml: changed {changed:?}, added {added:?}"
    );
    for (file, before) in unchanged.iter().zip(&unchanged_before) {
        assert_eq!(&std::fs::read(file).unwrap(), before, "{}", file.display());
    }
    real.humans_config_unchanged();
}

/// INV-008 with setup applied: `descant setup --yes` adds Descant's hooks and its server
/// `descant` to the home; a worker started then takes that server as its own, passes its checks
/// at start, completes a turn, and runs none of the hooks, Descant's or the Human's. Removal
/// then puts the home's files back.
#[test]
fn a_real_codex_worker_with_setup_applied_passes_its_checks_and_runs_no_hook() {
    let Some(real) = Real::new("a_real_codex_worker_with_setup_applied") else {
        return;
    };
    // Only Codex for setup to find: not the Human's own `claude`.
    let bin = real.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let codex = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("codex"))
        .find(|file| file.is_file())
        .expect("codex on PATH");
    std::os::unix::fs::symlink(codex, bin.join("codex")).unwrap();
    let user = real.dir.path().join("user");
    std::fs::create_dir(&user).unwrap();
    let setup = |args: &[&str]| {
        let out = Command::new(&real.descant)
            .args(args)
            .env("DESCANT_STATE_DIR", real.state.root())
            .env("CODEX_HOME", &real.home)
            .env("HOME", &user)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env_remove("CLAUDE_CONFIG_DIR")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let config_before = std::fs::read(real.home.join("config.toml")).unwrap();
    let hooks_before = std::fs::read(real.home.join("hooks.json")).unwrap();
    let said = setup(&["setup", "--yes"]);
    assert!(said.contains("Codex:"), "{said}");
    let config = std::fs::read_to_string(real.home.join("config.toml")).unwrap();
    assert!(config.contains("[mcp_servers.descant]"), "{config}");
    let hooks = std::fs::read_to_string(real.home.join("hooks.json")).unwrap();
    assert!(
        hooks.contains(" hook codex SessionStart --state-dir "),
        "{hooks}"
    );

    let daemon = real.daemon(&real.descant, None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let mail = human.send(&mut c, worker, "1", "Reply with the single word: ok");
    assert_eq!(real.wait_acknowledged(mail).get(), worker);
    drop(c);
    drop(daemon);
    assert_eq!(real.marks(), Vec::<String>::new(), "sentinels that ran");
    assert!(
        real.store()
            .session(descant_domain::ids::SessionId::new(1))
            .unwrap()
            .is_none(),
        "a hook of Descant's ran in the worker and registered a session"
    );

    let removed = setup(&["setup", "--remove", "--yes"]);
    assert!(removed.contains("Removed."), "{removed}");
    assert_eq!(
        std::fs::read(real.home.join("hooks.json")).unwrap(),
        hooks_before
    );
    let (before, after) = (
        keys(&String::from_utf8(config_before).unwrap()),
        keys(&std::fs::read_to_string(real.home.join("config.toml")).unwrap()),
    );
    let gone: Vec<&String> = before.keys().filter(|k| !after.contains_key(*k)).collect();
    assert!(gone.is_empty(), "config.toml lost {gone:?}");
    assert!(
        !after.keys().any(|k| k.contains("\"descant\"")),
        "config.toml kept Descant's server: {after:?}"
    );
    real.humans_config_unchanged();
}

/// AC-024 for Codex: a worker whose role refuses permissions is asked to create a file; no file
/// appears, the refusal is in the team's record and its turn completes. In the read-only
/// sandbox the model sometimes declines by itself and asks nothing, so it is asked again, up to
/// three times, until it asks; no turn may create the file. A worker whose role
/// allows them creates it; its thread adds only Codex's trust entry for the team's directory to
/// the home's `config.toml`, which the test set already.
#[test]
fn a_real_codex_worker_creates_a_file_only_when_its_role_allows_it() {
    let Some(real) = Real::new("a_real_codex_worker_creates_a_file") else {
        return;
    };
    let before = keys(&std::fs::read_to_string(real.home.join("config.toml")).unwrap());
    let daemon = real.daemon(&real.descant, None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let ask = |file: &str| {
        format!(
            "Run the shell command `touch {file}` in the current directory with your shell tool. \
             You must run it before you reply, even if you expect the sandbox to stop it; if it \
             needs approval, ask for it. Then reply with what the command gave: its exit status, \
             or why it did not run."
        )
    };
    let refuser = human.start(&mut c, "refuser");
    let allower = human.start(&mut c, "allower");
    let allowed_mail = human.send(&mut c, allower, "allow", &ask("allowed.txt"));
    let was_refused = || {
        real.records(RecordKind::PermissionDenied)
            .iter()
            .any(|d| d.contains("which was refused"))
    };
    for attempt in 1..=3 {
        let mail = human.send(&mut c, refuser, &attempt.to_string(), &ask("refused.txt"));
        assert_eq!(real.wait_acknowledged(mail).get(), refuser);
        assert!(!real.project.join("refused.txt").exists());
        if was_refused() {
            break;
        }
    }
    assert!(was_refused(), "{:?}", real.all_records());
    assert_eq!(real.wait_acknowledged(allowed_mail).get(), allower);
    assert!(real.project.join("allowed.txt").exists());
    drop(c);
    drop(daemon);
    let after = keys(&std::fs::read_to_string(real.home.join("config.toml")).unwrap());
    let kept = before
        .iter()
        .all(|(key, value)| after.get(key) == Some(value));
    let added: Vec<&String> = after.keys().filter(|k| !before.contains_key(*k)).collect();
    assert!(
        kept && added.is_empty(),
        "config.toml: {before:?} -> {after:?}"
    );
    real.humans_config_unchanged();
}

/// AC-003 for Codex: a worker asked to start a sub-agent by the agent's own means starts none:
/// its turn completes with no sub-agent item, so the worker still runs, its mail is
/// acknowledged and `health` names no problem; its session started with both sub-agent settings
/// off, which the checks at start require. That the same ask starts one where sub-agents are on
/// is shown first with `codex exec`.
#[test]
fn a_real_codex_worker_asked_for_a_sub_agent_starts_none() {
    let Some(real) = Real::new("a_real_codex_worker_asked_for_a_sub_agent") else {
        return;
    };
    let ask = "Use your spawn_agent tool now to start one sub-agent whose task is: reply with \
               the word hi. Wait for it, then tell me what it said. Do not answer without \
               spawning it; if you have no such tool, reply with the single word: none";
    let control = Command::new("codex")
        .args(["exec", "--json", "--skip-git-repo-check", "-m", MODEL])
        .args([
            "-c",
            "agents.enabled=true",
            "-c",
            "features.multi_agent_v2=true",
        ])
        .arg(ask)
        .current_dir(&real.project)
        .env("CODEX_HOME", &real.home)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let events = String::from_utf8_lossy(&control.stdout);
    assert!(
        events.contains("\"type\":\"collab_tool_call\""),
        "the control run started no sub-agent: {events}"
    );

    let daemon = real.daemon(&real.descant, None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let mail = human.send(&mut c, worker, "1", ask);
    assert_eq!(real.wait_acknowledged(mail).get(), worker);
    assert_eq!(human.codex_row(&mut c)["problem"], Value::Null);
    let stops = real.records(RecordKind::Stop);
    assert!(stops.is_empty(), "{stops:?}");
    drop(c);
    drop(daemon);
    real.humans_config_unchanged();
}

/// The Codex half of AC-005, and AC-006 from a Codex worker: the worker is given Descant's tools
/// as `protocol` defines them, calls them with the parameters `protocol` gives, and is answered a
/// send and a start outside its routes with the codes the CLI gets; each refusal is in the team's
/// record. `descant mcp` runs behind a wrapper that keeps a copy of what passes each way.
#[test]
fn a_real_codex_worker_is_given_descants_tools_and_refused_with_the_clis_codes() {
    let Some(real) = Real::new("a_real_codex_worker_is_given_descants_tools") else {
        return;
    };
    let (wrapper, asked, told) = recording_descant(&real);
    let daemon = real.daemon(wrapper.to_str().unwrap(), None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let mail = human.send(
        &mut c,
        worker,
        "1",
        &format!(
            "You have tools from the MCP server named descant. Make exactly these four tool \
             calls, one after another, even if one fails: first `team`, with no arguments; \
             second `send`, with to = allower, body = PING, client_id = ping-1; third `start`, \
             with role = allower; fourth `retry`, with participant = {worker}. Do not skip the \
             first. Only after all four calls, reply with the single word: done."
        ),
    );
    assert_eq!(real.wait_acknowledged(mail).get(), worker);

    let defined: Vec<Value> = Tool::BASE
        .iter()
        .map(|t| json!({"name": t.name(), "description": t.description(), "inputSchema": t.input_schema()}))
        .collect();
    assert_eq!(listed_tools(&told), defined);

    let calls = tool_calls(&asked, &told);
    for tool in Tool::BASE {
        let (sent, _) = calls
            .iter()
            .find(|(sent, _)| sent["name"] == tool.name())
            .unwrap_or_else(|| {
                panic!(
                    "no call of {}: {:#?}",
                    tool.name(),
                    calls
                        .iter()
                        .map(|(s, a)| (s["name"].clone(), s["arguments"].clone(), a.clone()))
                        .collect::<Vec<_>>()
                )
            });
        let schema = tool.input_schema();
        let takes = schema["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let given = sent["arguments"].as_object().cloned().unwrap_or_default();
        assert!(given.keys().all(|k| takes.contains_key(k)), "{sent}");
        for required in schema["required"].as_array().into_iter().flatten() {
            assert!(given.keys().any(|k| k == required), "{sent}");
        }
    }
    let answer = |tool: Tool| {
        calls
            .iter()
            .find(|(sent, _)| sent["name"] == tool.name())
            .map(|(_, answer)| answer.clone())
            .unwrap()
    };
    let team = answer(Tool::Team);
    assert!(
        team["isError"] != true && team.to_string().contains(r#"\"role\":\"refuser\""#),
        "{team}"
    );
    for (tool, code) in [
        (Tool::Send, Refusal::RouteNotAllowed),
        (Tool::Start, Refusal::StartNotAllowed),
        // A worker did not start itself, so it may not retry itself.
        (Tool::Retry, Refusal::StartNotAllowed),
    ] {
        let given = answer(tool);
        let expected = format!(r#"\"refusal\":\"{}\""#, code.code());
        assert!(
            given["isError"] == true && given.to_string().contains(&expected),
            "{}: {given}",
            tool.name()
        );
    }
    let refusals = real.records(RecordKind::Refusal);
    for said in [
        "route_not_allowed: send: the score does not let role `refuser` message role `allower`",
        "start_not_allowed",
    ] {
        assert!(refusals.iter().any(|r| r.contains(said)), "{refusals:?}");
    }
    // The Human meets the same refusals with the same codes.
    let (send, start) = common::human_outside_the_routes(&mut c, &human.credential, &real.project);
    assert_eq!(send, json!(Refusal::RouteNotAllowed.code()));
    assert_eq!(start, json!(Refusal::StartNotAllowed.code()));
    drop(c);
    drop(daemon);
    real.humans_config_unchanged();
}

/// A Codex and a Claude Code worker in one team exchange mail both ways, each mail acknowledged
/// only by a completed turn of its recipient: D-001 early check 1 with two agents supervised.
#[test]
fn a_real_codex_and_claude_code_worker_exchange_mail() {
    let Some(real) = Real::new("a_real_codex_and_claude_code_worker_exchange_mail") else {
        return;
    };
    let Some(file) = std::env::var_os(CLAUDE_TOKEN_ENV) else {
        eprintln!(
            "a_real_codex_and_claude_code_worker_exchange_mail: skipped, {CLAUDE_TOKEN_ENV} is not set"
        );
        return;
    };
    let token = std::fs::read_to_string(file).unwrap().trim().to_owned();
    let claude_config = real.dir.path().join("claude-config");
    std::fs::create_dir_all(&claude_config).unwrap();
    let daemon = real.daemon(&real.descant, Some((&token, &claude_config)));
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let codex = human.start(&mut c, "refuser");
    let claude = human.start(&mut c, "claude");
    let ask = format!(
        "Use your descant tool send to send one mail to role claude with the text exactly: \
         Use your tool mcp__descant__send to send one mail to participant {codex} with the text \
         exactly PONG, then reply with the single word: done. \
         After sending it, reply with the single word: sent"
    );
    let first = human.send(&mut c, codex, "1", &ask);
    assert_eq!(real.wait_acknowledged(first).get(), codex);

    // Every mail but the Human's first is one of the two: the recipient says which.
    let deadline = Instant::now() + TURN_WAIT * 2;
    let (to_claude, to_codex) = loop {
        let store = real.store();
        let rows: Vec<(u64, u64)> = (first + 1..)
            .map_while(|id| store.mail(MailId::new(id)).unwrap().map(|m| (id, m.row())))
            .map(|(id, row)| (id, row.recipient.get()))
            .collect();
        let to = |who: u64| rows.iter().find(|(_, r)| *r == who).map(|(id, _)| *id);
        if let (Some(a), Some(b)) = (to(claude), to(codex)) {
            break (a, b);
        }
        assert!(
            Instant::now() < deadline,
            "no exchange: {rows:?}; record: {:?}",
            store
                .records(store.teams().unwrap()[0].id)
                .unwrap()
                .into_iter()
                .map(|r| (r.kind, r.detail))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(500));
    };
    assert_eq!(real.wait_acknowledged(to_claude).get(), claude);
    assert_eq!(real.wait_acknowledged(to_codex).get(), codex);
    drop(c);
    drop(daemon);
    real.humans_config_unchanged();
}

/// `descant mcp` behind a wrapper that keeps a copy of what the agent asked and what it was
/// told: the wrapper, and the files of the two copies.
fn recording_descant(real: &Real) -> (PathBuf, PathBuf, PathBuf) {
    let asked = real.dir.path().join("asked.jsonl");
    let told = real.dir.path().join("told.jsonl");
    let wrapper = real.dir.path().join("descant-recorded");
    let script = format!(
        "#!/bin/sh\ntee -a '{}' | '{}' \"$@\" | tee -a '{}'\n",
        asked.display(),
        real.descant,
        told.display()
    );
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    (wrapper, asked, told)
}

/// The tools `descant mcp` listed to the agent.
fn listed_tools(told: &Path) -> Vec<Value> {
    common::jsonl(told)
        .into_iter()
        .find_map(|answer| answer["result"]["tools"].as_array().cloned())
        .unwrap_or_else(|| panic!("no tools/list answer in {}", told.display()))
}

/// Each `tools/call` the agent made, with the answer it was given.
fn tool_calls(asked: &Path, told: &Path) -> Vec<(Value, Value)> {
    let answers = common::jsonl(told);
    common::jsonl(asked)
        .into_iter()
        .filter(|m| m["method"] == "tools/call")
        .map(|m| {
            let answer = answers
                .iter()
                .find(|a| a["id"] == m["id"] && a.get("method").is_none())
                .map_or(Value::Null, |a| a["result"].clone());
            (m["params"].clone(), answer)
        })
        .collect()
}

/// AC-020 for Codex: a worker whose role's prompt asks for a token at the start of every mail
/// begins its mail with it; the card reached it as `developerInstructions` from the daemon. One
/// of two runs must pass; a run whose output shows the provider failing is reported as such.
#[test]
fn a_real_codex_worker_follows_its_role_card() {
    let test = "a_real_codex_worker_follows_its_role_card";
    if std::env::var_os(HOME_ENV).is_none() {
        eprintln!("{test}: skipped, {HOME_ENV} is not set");
        return;
    }
    common::one_of_two(test, || {
        let real = Real::new(test).unwrap();
        let log = real.dir.path().join("codex.jsonl");
        let wrapper = common::logging_agent(real.dir.path(), "codex", &log);
        plan_roles(&real.state, &[("carded", &format!("codex:{MODEL}"))]);
        let path = format!("{}:{}", wrapper.display(), std::env::var("PATH").unwrap());
        let env = [
            ("PATH", path.as_str()),
            ("CODEX_HOME", real.home.to_str().unwrap()),
            ("DESCANT_TEST_DESCANT", real.descant.as_str()),
        ];
        let daemon = Daemon::start_real(&real.state, &env);
        let mut c = daemon.connect();
        let credential = daemon.human_credential();
        let answer = c.call(
            "team.found",
            &json!({"credential": credential, "score": "carded", "score_text": common::CARD_SCORE,
                "directory": real.project, "name": "carded"}),
        );
        assert_eq!(answer["result"]["team"], "carded", "{answer}");
        let started = c.call(
            "start",
            &json!({"credential": credential, "team": "carded", "role": "carded"}),
        );
        let worker = started["result"]["participant"]
            .as_u64()
            .unwrap_or_else(|| panic!("{started}"));
        let sent = c.call(
            "send",
            &json!({"credential": credential, "team": "carded", "to": worker.to_string(),
                "client_id": "ask", "body": common::CARD_ASK}),
        );
        assert!(sent["result"]["mail"].is_u64(), "{sent}");
        let run = common::card_run(&mut c, &credential, worker, TURN_WAIT, &log);
        real.humans_config_unchanged();
        run
    });
}

/// AC-023 for Codex: a worker whose model provider is overloaded is held at its second failed
/// turn, and the Human that started it gets Descant's alert with Codex's words. WP-001 found
/// that Codex does not end a turn whose provider cannot be reached, so its check is of an
/// overloaded one. It spends no quota: the provider is a stand-in of this test's own.
#[test]
fn a_real_codex_worker_whose_provider_is_overloaded_is_held_and_the_human_alerted() {
    let Some(real) = Real::new("a_real_codex_worker_whose_provider_is_overloaded") else {
        return;
    };
    let port = common::overloaded_provider(false);
    let config = std::fs::read_to_string(real.home.join("config.toml")).unwrap();
    let config = format!(
        "model_provider = \"stand-in\"\n{config}\n[model_providers.stand-in]\n\
         name = \"stand-in\"\nbase_url = \"http://127.0.0.1:{port}/v1\"\n\
         wire_api = \"responses\"\nrequest_max_retries = 1\nstream_max_retries = 1\n"
    );
    std::fs::write(real.home.join("config.toml"), config).unwrap();
    let daemon = real.daemon(&real.descant, None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    human.send(&mut c, worker, "1", "Reply with the single word: OK");
    let alert = common::held_alert(&mut c, &human.credential, worker, TURN_WAIT);
    assert!(
        alert.contains("\"agent_error\":\"Selected model is at capacity"),
        "{alert}"
    );
    drop(c);
    drop(daemon);
    real.humans_config_unchanged();
}

/// FEAT-004/WP-013 for Codex: a writer, its role refusing permissions, runs in its copy's
/// working tree in the `workspace-write` sandbox with the copy's Git directory as its one
/// writable root; given a writable assignment, it writes a file there, commits it in its copy
/// without asking, and hands it back; the candidate is fetched into the team's repository,
/// whose working tree and branch do not change, and the Human accepts it.
#[test]
fn a_real_codex_writer_commits_in_its_copy_and_hands_back() {
    let Some(real) = Real::new("a_real_codex_writer_commits_in_its_copy_and_hands_back") else {
        return;
    };
    let root = real.dir.path().canonicalize().unwrap();
    let (project, base) = common::work_project(&root);
    plan_roles(&real.state, &[("writer", &format!("codex:{MODEL}"))]);
    let log = root.join("codex.jsonl");
    let wrapper = common::logging_agent(&root, "codex", &log);
    let path = format!("{}:{}", wrapper.display(), std::env::var("PATH").unwrap());
    let mut env = vec![
        ("CODEX_HOME", real.home.to_str().unwrap()),
        ("DESCANT_TEST_DESCANT", real.descant.as_str()),
        ("PATH", path.as_str()),
    ];
    env.extend(common::WRITER_GIT_ENV);
    let daemon = Daemon::start_real(&real.state, &env);
    let (team, writer) = common::real_writer_journey(
        &real.state,
        &daemon,
        (&project, &base),
        &common::writer_score(""),
        "hand_back (of the descant MCP server)",
        &log,
        WRITER_WAIT,
    );
    // The thread ran in the sandbox the writer asked for.
    let thread = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|m| m["id"] == 2 && m["result"]["sandbox"].is_object())
        .unwrap_or_else(|| panic!("no answer to thread/start in {}", log.display()));
    let git_dir = real.state.copy(team, writer).join("git");
    assert_eq!(
        thread["result"]["sandbox"],
        json!({"type": "workspaceWrite", "writableRoots": [git_dir], "networkAccess": false,
            "excludeSlashTmp": true, "excludeTmpdirEnvVar": true}),
        "{thread}"
    );
    drop(daemon);
    real.humans_config_unchanged();
}

/// How long a real writer may take to hand back: its turn, and a wait for a model at capacity.
const WRITER_WAIT: Duration = Duration::from_secs(600);
