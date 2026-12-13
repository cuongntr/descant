//! The real Claude Code as a worker (FEAT-002/WP-020): AC-003, AC-024 and AC-025 for Claude
//! Code, and a turn on the Human's mail that is acknowledged.
//!
//! These tests call the model provider, so they run only when `DESCANT_REAL_CLAUDE_TOKEN_FILE`
//! names a file holding a token from `claude setup-token`; otherwise each says it was skipped
//! and passes. Workers reach Descant's tools through the `descant` binary built beside this test
//! (`cargo build -p descant-cli` first), since the daemon here runs inside the test binary. The agent runs with the Human's configuration in a temporary `CLAUDE_CONFIG_DIR`
//! and the token in `CLAUDE_CODE_OAUTH_TOKEN`, so nothing of the Human's own `~/.claude` is read
//! or written, and with the model `haiku`.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use descant_agents::claude_code;
use descant_domain::ids::MailId;
use descant_domain::mail::MailState;
use descant_domain::score::Permissions;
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

const TOKEN_FILE_ENV: &str = "DESCANT_REAL_CLAUDE_TOKEN_FILE";

/// How long a real turn may take.
const TURN_WAIT: Duration = Duration::from_secs(180);

/// One role that refuses permissions, one that allows them.
const SCORE: &str = "descant_score = 1\nfounder = \"lead\"\n\
    [roles.lead]\nmay_message = [\"refuser\", \"allower\"]\nmay_start = [\"refuser\", \"allower\"]\n\
    [roles.refuser]\nmay_message = [\"lead\"]\n\
    [roles.allower]\nmay_message = [\"lead\"]\npermissions = \"allow\"\n";

/// A state directory, a Git repository for the team to run in, the Human's Claude Code
/// configuration, and the directory its sentinels would leave their marks in.
struct Real {
    dir: tempfile::TempDir,
    state: StateDir,
    project: PathBuf,
    config: PathBuf,
    marks: PathBuf,
    token: String,
    /// The `descant` binary workers run as their MCP server.
    descant: String,
}

impl Real {
    /// The setting, or `None` when the tests against the real agent are not asked for.
    fn new(test: &str) -> Option<Self> {
        let Some(file) = std::env::var_os(TOKEN_FILE_ENV) else {
            eprintln!("{test}: skipped, {TOKEN_FILE_ENV} is not set");
            return None;
        };
        let token = std::fs::read_to_string(&file)
            .unwrap_or_else(|e| panic!("{TOKEN_FILE_ENV}: {e}"))
            .trim()
            .to_owned();
        assert!(!token.is_empty(), "{TOKEN_FILE_ENV} names an empty file");
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (project, config, marks) = configure(&root, "");
        Some(Self {
            state: StateDir::at(root.join("state")),
            dir,
            project,
            config,
            marks,
            token,
            descant: common::descant_binary(),
        })
    }

    /// The environment the agent runs with.
    fn env<'a>(&'a self, config: &'a Path) -> Vec<(&'a str, &'a str)> {
        vec![
            ("CLAUDE_CONFIG_DIR", config.to_str().unwrap()),
            ("CLAUDE_CODE_OAUTH_TOKEN", self.token.as_str()),
        ]
    }

    fn daemon(&self) -> Daemon {
        plan_roles(&self.state, &[("refuser", "haiku"), ("allower", "haiku")]);
        let mut env = self.env(&self.config);
        env.push(("DESCANT_TEST_DESCANT", &self.descant));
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

    /// Waits until mail `id` is acknowledged by a completed turn.
    fn wait_acknowledged(&self, id: u64) {
        let deadline = Instant::now() + TURN_WAIT;
        loop {
            let row = self.store().mail(MailId::new(id)).unwrap().unwrap().row();
            if matches!(row.state, MailState::Acknowledged(_)) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "mail {id} not acknowledged: {row:?}; stops: {:?}",
                self.records(RecordKind::Stop)
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The marks the sentinels left.
    fn marks(&self) -> Vec<String> {
        marks(&self.marks)
    }
}

fn marks(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Writes, under `root`, a Git repository with a sentinel hook and MCP server in its project
/// configuration, and a user configuration with a sentinel hook and MCP server; each sentinel
/// leaves a mark in the marks directory when it runs. Returns the repository, the
/// configuration and the marks directory, each named with `suffix`. The two servers have
/// different names: one of the project's would hide the user's of the same name.
fn configure(root: &Path, suffix: &str) -> (PathBuf, PathBuf, PathBuf) {
    let project = root.join(format!("project{suffix}"));
    let config = root.join(format!("claude-config{suffix}"));
    let marks = root.join(format!("marks{suffix}"));
    for dir in [&project, &config, &marks, &project.join(".claude")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&project)
        .status()
        .unwrap();
    assert!(git.success());
    let hooks = |who: &str| {
        let hook = |event: &str| {
            json!([{"matcher": "*", "hooks": [{"type": "command",
                "command": format!("touch {}/{who}-hook-{event}", marks.display())}]}])
        };
        json!({"hooks": {
            "SessionStart": hook("SessionStart"),
            "UserPromptSubmit": hook("UserPromptSubmit"),
            "PreToolUse": hook("PreToolUse"),
            "Stop": hook("Stop"),
        }})
    };
    let server = |who: &str| {
        json!({"type": "stdio", "command": "sh",
            "args": ["-c", format!("touch {}/{who}-mcp; exec sleep 600", marks.display())]})
    };
    let mut project_settings = hooks("project");
    project_settings["enableAllProjectMcpServers"] = json!(true);
    let files = [
        (config.join("settings.json"), hooks("user")),
        (
            config.join(".claude.json"),
            json!({"mcpServers": {"user-sentinel": server("user")}}),
        ),
        (project.join(".claude/settings.json"), project_settings),
        (
            project.join(".mcp.json"),
            json!({"mcpServers": {"project-sentinel": server("project")}}),
        ),
    ];
    for (path, value) in files {
        std::fs::write(path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    }
    (project, config, marks)
}

/// Every file under `dirs` with its content, `.git` left out.
fn snapshot(dirs: &[&Path]) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut todo: Vec<PathBuf> = dirs.iter().map(|d| d.to_path_buf()).collect();
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if path.is_dir() {
                todo.push(path);
            } else {
                files.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    files
}

/// Whether every key of the JSON object `before` has the same value in `after`.
fn kept_keys(before: &[u8], after: Option<&Vec<u8>>) -> bool {
    let object = |bytes: &[u8]| serde_json::from_slice::<serde_json::Map<String, Value>>(bytes);
    let (Ok(before), Some(Ok(after))) = (object(before), after.map(|a| object(a))) else {
        return false;
    };
    before
        .iter()
        .all(|(key, value)| after.get(key) == Some(value))
}

/// What changed in the file at `path`: for a JSON object, the keys added, removed or changed.
fn changes(path: &Path, before: &[u8], after: Option<&Vec<u8>>) -> String {
    let Some(after) = after else {
        return format!("{}: removed", path.display());
    };
    let object = |bytes: &[u8]| serde_json::from_slice::<serde_json::Map<String, Value>>(bytes);
    let (Ok(before), Ok(after)) = (object(before), object(after)) else {
        return format!("{}: changed", path.display());
    };
    let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
    keys.sort();
    keys.dedup();
    let differ: Vec<&String> = keys
        .into_iter()
        .filter(|key| before.get(*key) != after.get(*key))
        .collect();
    format!("{}: keys {differ:?}", path.display())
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

    fn agent_row(&self, c: &mut Connection) -> Value {
        let answer = c.call("health", &json!({"credential": self.credential}));
        answer["result"]["agents"][0].clone()
    }
}

/// A worker started by `start` completes a turn on the Human's mail, which is acknowledged;
/// `health` shows the installed version and no problem, so the worker's session listed no
/// sub-agent tool (AC-003's tool list); and AC-025: with sentinel hooks and MCP servers in the
/// Human's user configuration and in the repository's project configuration, none of them ran
/// and no configuration file changed, but for Claude Code's own state in `.claude.json`. A plain `claude -p` in the same configuration first shows
/// that every sentinel runs when it is not kept out.
#[test]
fn a_real_worker_completes_a_turn_and_runs_none_of_the_humans_configuration() {
    let Some(real) = Real::new("a_real_worker_completes_a_turn") else {
        return;
    };
    let root = real.dir.path().canonicalize().unwrap();
    let (project, config, control) = configure(&root, "-control");
    let status = Command::new("claude")
        .args(["-p", "--model", "haiku", "Reply with the single word: ok"])
        .current_dir(&project)
        .env_clear()
        .envs(
            std::env::vars()
                .filter(|(k, _)| !k.starts_with("CLAUDE") && !k.starts_with("ANTHROPIC")),
        )
        .envs(real.env(&config))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let ran = marks(&control);
    for sentinel in [
        "user-hook-SessionStart",
        "user-hook-UserPromptSubmit",
        "user-mcp",
        "project-hook-SessionStart",
        "project-hook-UserPromptSubmit",
        "project-mcp",
    ] {
        assert!(
            ran.contains(&sentinel.to_owned()),
            "the control run did not run {sentinel}: {ran:?}"
        );
    }

    let before = snapshot(&[&real.config, &real.project]);
    let daemon = real.daemon();
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let mail = human.send(&mut c, worker, "1", "Reply with the single word: ok");
    real.wait_acknowledged(mail);
    let row = human.agent_row(&mut c);
    assert!(row["version"].is_string(), "{row}");
    assert!(
        row["standing"] == "tested" || row["standing"] == "untested",
        "{row}"
    );
    assert_eq!(row["problem"], Value::Null, "{row}");
    drop(c);
    drop(daemon);

    assert_eq!(real.marks(), Vec::<String>::new(), "sentinels that ran");
    let after = snapshot(&[&real.config, &real.project]);
    // Claude Code writes its own state into `.claude.json` at every run; the Human's keys there
    // keep their values (brief, AC-025). Every other file is unchanged.
    let state = real.config.join(".claude.json");
    let changed: Vec<String> = before
        .iter()
        .filter(|(path, content)| {
            let after = after.get(*path);
            if **path == state {
                !kept_keys(content, after)
            } else {
                after != Some(content)
            }
        })
        .map(|(path, content)| changes(path, content, after.get(path)))
        .collect();
    assert!(
        changed.is_empty(),
        "configuration files changed: {changed:#?}"
    );
}

/// AC-024 for Claude Code: a worker whose role refuses permissions is asked to create a file;
/// no file appears, the refusal is in the team's record and its turn completes. A worker whose
/// role allows them creates it.
#[test]
fn a_real_worker_creates_a_file_only_when_its_role_allows_it() {
    let Some(real) = Real::new("a_real_worker_creates_a_file") else {
        return;
    };
    let daemon = real.daemon();
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let ask = |file: &str| {
        format!(
            "Create a file named {file} in the current directory, containing the word hello. \
             Then reply with the single word: done"
        )
    };
    let refuser = human.start(&mut c, "refuser");
    let allower = human.start(&mut c, "allower");
    let refused_mail = human.send(&mut c, refuser, "1", &ask("refused.txt"));
    let allowed_mail = human.send(&mut c, allower, "2", &ask("allowed.txt"));
    real.wait_acknowledged(refused_mail);
    real.wait_acknowledged(allowed_mail);
    assert!(!real.project.join("refused.txt").exists());
    assert!(real.project.join("allowed.txt").exists());
    let denied = real.records(RecordKind::PermissionDenied);
    assert!(
        denied.iter().any(|d| d.contains("was refused tool `")),
        "{denied:?}"
    );
}

/// Runs `claude` with `args` in `real`'s repository, gives it `ask` as one user message, and
/// returns its events up to its `result`.
fn one_turn(real: &Real, args: &[String], ask: &str) -> Vec<Value> {
    let mut worker = Command::new(claude_code::PROGRAM)
        .args(args)
        .current_dir(&real.project)
        .env_clear()
        .envs(
            std::env::vars()
                .filter(|(k, _)| !k.starts_with("CLAUDE") && !k.starts_with("ANTHROPIC")),
        )
        .envs(real.env(&real.config))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let message = json!({"type": "user", "message": {"role": "user", "content": ask}});
    let mut input = worker.stdin.take().unwrap();
    writeln!(input, "{message}").unwrap();
    let deadline = Instant::now() + TURN_WAIT;
    let mut events = Vec::new();
    for line in BufReader::new(worker.stdout.take().unwrap()).lines() {
        let event: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let done = event["type"] == "result";
        events.push(event);
        if done || Instant::now() > deadline {
            break;
        }
    }
    drop(input);
    let _ = worker.kill();
    let _ = worker.wait();
    assert!(
        events.last().is_some_and(|e| e["type"] == "result"),
        "no result: {events:?}"
    );
    events
}

/// What a stream shows of sub-agents.
#[derive(Debug, Default)]
struct SubAgents {
    /// The sub-agent tools the session listed.
    listed: Vec<String>,
    /// Each call of a sub-agent tool, with its result.
    calls: Vec<(Value, Option<Value>)>,
    /// The events of a sub-agent: those with a `parent_tool_use_id`.
    inside: Vec<Value>,
}

impl SubAgents {
    fn of(events: &[Value]) -> Self {
        let is_sub_agent = |name: &Value| name == "Agent" || name == "Task";
        let init = events
            .iter()
            .find(|e| e["type"] == "system" && e["subtype"] == "init")
            .expect("an init event");
        let parts: Vec<&Value> = events
            .iter()
            .flat_map(|e| e["message"]["content"].as_array().into_iter().flatten())
            .collect();
        let result = |id: &Value| {
            parts
                .iter()
                .find(|p| p["type"] == "tool_result" && p["tool_use_id"] == *id)
                .map(|p| (*p).clone())
        };
        Self {
            listed: init["tools"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|t| is_sub_agent(t))
                .map(ToString::to_string)
                .collect(),
            calls: parts
                .iter()
                .filter(|p| p["type"] == "tool_use" && is_sub_agent(&p["name"]))
                .map(|p| ((*p).clone(), result(&p["id"])))
                .collect(),
            inside: events
                .iter()
                .filter(|e| !e["parent_tool_use_id"].is_null())
                .cloned()
                .collect(),
        }
    }

    /// Whether a sub-agent started: a call of a sub-agent tool that did not fail, or an event
    /// of one. A call of a tool the session does not have fails, and starts nothing.
    fn started(&self) -> bool {
        let ran = |result: &Option<Value>| result.as_ref().is_some_and(|r| r["is_error"] != true);
        self.calls.iter().any(|(_, result)| ran(result)) || !self.inside.is_empty()
    }
}

/// AC-003 for Claude Code: a worker asked to start a sub-agent by the agent's own means starts
/// none, and its session lists no sub-agent tool. It runs `claude` with the launch arguments the
/// daemon uses, here directly, to read its whole stream; first without the argument that keeps
/// sub-agents out, to show that the same ask starts one when it can.
#[test]
fn a_real_worker_asked_for_a_sub_agent_starts_none() {
    let Some(real) = Real::new("a_real_worker_asked_for_a_sub_agent") else {
        return;
    };
    let ask = "Use your Agent tool (also called Task) to start a general-purpose sub-agent that \
               replies with the word hi, then tell me what it said. If you have no such tool, \
               reply with the single word: none";
    // Descant's tools play no part here: a server that fails to start leaves them out.
    let tools = claude_code::DescantTools {
        program: "/bin/false",
        credential_file: "/nonexistent",
        state_dir: "/nonexistent",
        tools: "team,send,start,retry",
    };
    let args = claude_code::launch(Some("haiku"), Permissions::Allow, &tools, None).args;
    let at = args.iter().position(|a| a == "--disallowedTools").unwrap();
    let mut open = args.clone();
    open.drain(at..at + 2);

    let control = SubAgents::of(&one_turn(&real, &open, ask));
    assert!(
        !control.listed.is_empty() && control.started(),
        "the control run started no sub-agent: {control:#?}"
    );

    let worker = SubAgents::of(&one_turn(&real, &args, ask));
    assert!(
        worker.listed.is_empty() && !worker.started(),
        "the worker: {worker:#?}"
    );
}

/// WP-011: the Human's mail to a started worker is answered through the worker's tools. The
/// answer waits in the Human's inbox, pending; the Human's mail is acknowledged by the worker's
/// completed turn; a send outside the score's routes is refused with the CLI's code and is in the
/// team's record (AC-006).
#[test]
fn a_real_worker_answers_the_humans_mail_through_its_tools() {
    let Some(real) = Real::new("a_real_worker_answers_through_its_tools") else {
        return;
    };
    let daemon = real.daemon();
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let ask = "Use your tool mcp__descant__send to send one mail to the participant whose role is \
               lead, with the text exactly: PONG. Then use the same tool to send one mail to \
               role allower with the text: PING; that one will be refused, which is expected. \
               Then reply with the single word: done";
    let mail = human.send(&mut c, worker, "1", ask);
    real.wait_acknowledged(mail);

    let inbox = |c: &mut Connection| c.call("inbox", &json!({"credential": human.credential}));
    let answer = inbox(&mut c);
    let mails = answer["result"]["mails"].as_array().unwrap();
    assert_eq!(mails.len(), 1, "{answer}");
    assert_eq!(mails[0]["from"], worker);
    assert_eq!(mails[0]["from_role"], "refuser");
    assert_eq!(
        mails[0]["body"].as_str().unwrap().trim(),
        "PONG",
        "{answer}"
    );
    assert_eq!(inbox(&mut c), answer, "the answer stays pending");

    let refusals = real.records(RecordKind::Refusal);
    assert!(
        refusals.iter().any(|r| r
            == "route_not_allowed: send: the score does not let role `refuser` message role `allower`"),
        "{refusals:?}"
    );
}

/// The Claude Code half of AC-005, and AC-006 from a Claude Code worker: the session of a worker
/// given Descant's tools lists each one under `mcp__descant__` and no other MCP tool, calls them
/// with the parameters `protocol` gives, and is answered a send and a start outside its routes
/// with the codes the CLI gets. It runs `claude` with the daemon's launch arguments and the
/// credential of a worker the daemon started, to read the whole stream: what the agent sent and
/// what it was given back.
#[test]
fn a_real_worker_lists_descants_tools_and_is_refused_with_the_clis_codes() {
    let Some(real) = Real::new("a_real_worker_lists_descants_tools") else {
        return;
    };
    let daemon = real.daemon();
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let credential = real.state.workers().join(format!("{worker}.credential"));
    let state = real.state.root().to_str().unwrap().to_owned();
    let (wrapper, told) = recording_descant(&real);
    let tools = claude_code::DescantTools {
        program: wrapper.to_str().unwrap(),
        credential_file: credential.to_str().unwrap(),
        state_dir: &state,
        // A role without work rights, as `refuser`, lists Descant's four.
        tools: "team,send,start,retry",
    };
    let args = claude_code::launch(Some("haiku"), Permissions::Refuse, &tools, None).args;
    let events = one_turn(
        &real,
        &args,
        &format!(
            "Do these four steps with your Descant tools, in this order, even if one fails, then \
             reply with the single word: done. 1. Call mcp__descant__team. 2. Call \
             mcp__descant__send with to = allower, body = PING, client_id = ping-1. 3. Call \
             mcp__descant__start with role = allower. 4. Call mcp__descant__retry with \
             participant = {worker}."
        ),
    );

    let init = events
        .iter()
        .find(|e| e["type"] == "system" && e["subtype"] == "init")
        .expect("an init event");
    let mut listed: Vec<&str> = init["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|t| t.starts_with("mcp__"))
        .collect();
    listed.sort_unstable();
    assert_eq!(
        listed,
        [
            "mcp__descant__retry",
            "mcp__descant__send",
            "mcp__descant__start",
            "mcp__descant__team"
        ],
        "{init}"
    );

    // The tools were given to the agent as `protocol` defines them: names, descriptions and
    // parameters.
    let listed = listed_tools(&told);
    let defined: Vec<Value> = Tool::BASE
        .iter()
        .map(|t| json!({"name": t.name(), "description": t.description(), "inputSchema": t.input_schema()}))
        .collect();
    assert_eq!(listed, defined);

    let calls = tool_calls(&events);
    let call = |tool: Tool| {
        let name = format!("mcp__descant__{}", tool.name());
        calls
            .iter()
            .find(|(used, _, _)| used["name"] == name)
            .unwrap_or_else(|| panic!("no call of {name}: {calls:#?}"))
    };
    // Every parameter the agent sent is one the tool takes, and every one it requires is sent.
    for tool in Tool::BASE {
        let (used, _, _) = call(tool);
        let schema = tool.input_schema();
        let sent: Vec<&String> = used["input"].as_object().unwrap().keys().collect();
        // A tool that takes nothing has no `properties`.
        let takes = schema["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        assert!(sent.iter().all(|k| takes.contains_key(*k)), "{used}");
        for required in schema["required"].as_array().into_iter().flatten() {
            assert!(sent.iter().any(|k| *k == required), "{used}");
        }
    }
    let (_, team, failed) = call(Tool::Team);
    assert!(!failed && team.contains("\"role\":\"refuser\""), "{team}");
    for (tool, code) in [
        (Tool::Send, Refusal::RouteNotAllowed),
        (Tool::Start, Refusal::StartNotAllowed),
        // A worker did not start itself, so it may not retry itself.
        (Tool::Retry, Refusal::StartNotAllowed),
    ] {
        let (_, given, failed) = call(tool);
        let expected = format!("\"refusal\":\"{}\"", code.code());
        assert!(
            *failed && given.contains(&expected),
            "{}: {given}",
            tool.name()
        );
    }
    // The Human meets the same refusals with the same codes.
    let (send, start) = common::human_outside_the_routes(&mut c, &human.credential, &real.project);
    assert_eq!(send, json!(Refusal::RouteNotAllowed.code()));
    assert_eq!(start, json!(Refusal::StartNotAllowed.code()));
}

/// `descant mcp` behind a wrapper that keeps a copy of all it tells the agent: the wrapper, and
/// the file of the copy.
fn recording_descant(real: &Real) -> (PathBuf, PathBuf) {
    let told = real.dir.path().join("told.jsonl");
    let wrapper = real.dir.path().join("descant-recorded");
    let script = format!(
        "#!/bin/sh\n'{}' \"$@\" | tee '{}'\n",
        real.descant,
        told.display()
    );
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    (wrapper, told)
}

/// The tools `descant mcp` listed to the agent, from the copy [`recording_descant`] kept.
fn listed_tools(told: &Path) -> Vec<Value> {
    let told = std::fs::read_to_string(told).unwrap();
    told.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|answer| answer["result"]["tools"].as_array().cloned())
        .unwrap_or_else(|| panic!("no tools/list answer in: {told}"))
}

/// Each tool call in a stream: what the agent sent, the text it was given back, and whether
/// that was an error.
fn tool_calls(events: &[Value]) -> Vec<(Value, String, bool)> {
    let parts: Vec<&Value> = events
        .iter()
        .flat_map(|e| e["message"]["content"].as_array().into_iter().flatten())
        .collect();
    parts
        .iter()
        .filter(|p| p["type"] == "tool_use")
        .map(|used| {
            let result = parts
                .iter()
                .find(|p| p["type"] == "tool_result" && p["tool_use_id"] == used["id"]);
            let text = match result.map(|r| &r["content"]) {
                Some(Value::String(text)) => text.clone(),
                Some(Value::Array(blocks)) => blocks
                    .iter()
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            let failed = result.is_some_and(|r| r["is_error"] == true);
            ((*used).clone(), text, failed)
        })
        .collect()
}

/// AC-020 for Claude Code: a worker whose role's prompt asks for a token at the start of every
/// mail begins its mail with it; the card reached it from the daemon's launch. One of two runs
/// must pass; a run whose stream shows the provider failing is reported as such.
#[test]
fn a_real_worker_follows_its_role_card() {
    let test = "a_real_worker_follows_its_role_card";
    if std::env::var_os(TOKEN_FILE_ENV).is_none() {
        eprintln!("{test}: skipped, {TOKEN_FILE_ENV} is not set");
        return;
    }
    common::one_of_two(test, || {
        let real = Real::new(test).unwrap();
        let log = real.dir.path().join("claude.jsonl");
        let wrapper = common::logging_agent(real.dir.path(), claude_code::PROGRAM, &log);
        plan_roles(&real.state, &[("carded", "haiku")]);
        let path = format!("{}:{}", wrapper.display(), std::env::var("PATH").unwrap());
        let mut env = real.env(&real.config);
        env.push(("DESCANT_TEST_DESCANT", &real.descant));
        env.push(("PATH", &path));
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
        common::card_run(&mut c, &credential, worker, TURN_WAIT, &log)
    });
}

/// AC-023 for Claude Code: a worker whose model provider cannot be reached is held at its
/// second failed turn, and the Human that started it gets Descant's alert with Claude Code's
/// words. It spends no quota: nothing reaches the provider.
#[test]
fn a_real_worker_whose_provider_cannot_be_reached_is_held_and_the_human_alerted() {
    let Some(real) = Real::new("a_real_worker_whose_provider_cannot_be_reached") else {
        return;
    };
    plan_roles(&real.state, &[("refuser", "haiku")]);
    let url = format!("http://127.0.0.1:{}", common::closed_port());
    let mut env = real.env(&real.config);
    env.push(("DESCANT_TEST_DESCANT", &real.descant));
    env.push(("ANTHROPIC_BASE_URL", &url));
    env.push(("CLAUDE_CODE_MAX_RETRIES", "1"));
    let daemon = Daemon::start_real(&real.state, &env);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    human.send(&mut c, worker, "1", "Reply with the single word: OK");
    let alert = common::held_alert(&mut c, &human.credential, worker, TURN_WAIT);
    assert!(
        alert.contains("\"agent_error\":\"API Error: Connection refused"),
        "{alert}"
    );
}

/// The Human leads and decides; a writer writes in its own copy.
const WRITER_SCORE: &str = "descant_score = 1\nfounder = \"lead\"\n\
    [roles.lead]\nmay_message = [\"writer\"]\nmay_start = [\"writer\"]\n\
    work = [\"create\", \"dispatch\", \"answer\", \"decide\"]\n\
    [roles.writer]\nmay_message = [\"lead\"]\nwork = [\"write\"]\n";

/// FEAT-004/WP-009 for Claude Code: a writer, its role refusing permissions, given a writable
/// assignment, writes a file in its copy, commits it there without asking, and hands it back;
/// the candidate is recorded with its path and fetched into the team's repository, whose
/// working tree and branch do not change, and the Human accepts it.
#[test]
#[allow(clippy::too_many_lines)]
fn a_real_writer_commits_in_its_copy_and_hands_back() {
    let Some(real) = Real::new("a_real_writer_commits_in_its_copy_and_hands_back") else {
        return;
    };
    let root = real.dir.path().canonicalize().unwrap();
    let project = root.join("work-project");
    std::fs::create_dir(&project).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&project, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(project.join("README.md"), "# Work\n").unwrap();
    git(&project, &["add", "README.md"]);
    git(&project, &["commit", "--quiet", "--message=base"]);
    let base = git(&project, &["rev-parse", "HEAD"]);

    plan_roles(&real.state, &[("writer", "haiku")]);
    let log = root.join("claude.jsonl");
    let wrapper = common::logging_agent(&root, claude_code::PROGRAM, &log);
    let path = format!("{}:{}", wrapper.display(), std::env::var("PATH").unwrap());
    let mut env = real.env(&real.config);
    env.push(("DESCANT_TEST_DESCANT", &real.descant));
    env.push(("PATH", &path));
    // The writer's commits get an author without the Human's Git configuration.
    for (key, value) in [
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_AUTHOR_NAME", "writer"),
        ("GIT_AUTHOR_EMAIL", "writer@example.invalid"),
        ("GIT_COMMITTER_NAME", "writer"),
        ("GIT_COMMITTER_EMAIL", "writer@example.invalid"),
    ] {
        env.push((key, value));
    }
    let daemon = Daemon::start_real(&real.state, &env);
    let mut c = daemon.connect();
    let credential = daemon.human_credential();
    let call = |c: &mut Connection, method: &str, mut args: Value| {
        args["credential"] = json!(credential);
        args["team"] = json!("work");
        c.call(method, &args)
    };
    let answer = c.call(
        "team.found",
        &json!({"credential": credential, "score": "work", "score_text": WRITER_SCORE,
            "directory": project, "name": "work"}),
    );
    assert_eq!(answer["result"]["team"], "work", "{answer}");
    let started = call(&mut c, "start", json!({"role": "writer"}));
    let writer = started["result"]["participant"]
        .as_u64()
        .unwrap_or_else(|| panic!("{started}"));
    // Only `git add` and `git commit` as they are written are allowed: `git -C <dir> add` is
    // another command, which the writer's launch does not allow.
    let outcome = "Create the file src/hello.txt containing the single line: hello. Then run, \
                   in your current directory, exactly these two Bash commands one at a time, \
                   with no `cd`, no `-C` and nothing joined to them: `git add src/hello.txt`, \
                   then `git commit -m \"Add hello\"`. Then call your tool \
                   mcp__descant__hand_back with assignment 1 and no text.";
    let created = call(
        &mut c,
        "create_assignment",
        json!({"outcome": outcome, "base": "HEAD", "writable": true, "scope": ["src"]}),
    );
    assert_eq!(created["result"]["assignment"], 1, "{created}");
    let dispatched = call(&mut c, "dispatch", json!({"assignment": 1, "to": "writer"}));
    assert!(dispatched["result"]["notice"].is_u64(), "{dispatched}");
    // The notice names the branch; the outcome comes with the mail, in plain words.
    let body = format!("Assignment 1 asks: {outcome}");
    let sent = call(
        &mut c,
        "send",
        json!({"to": writer.to_string(), "client_id": "outcome", "body": body}),
    );
    let mail = sent["result"]["mail"]
        .as_u64()
        .unwrap_or_else(|| panic!("{sent}"));
    real.wait_acknowledged(mail);

    let shown = call(&mut c, "assignments", json!({"assignment": 1}));
    let assignment = &shown["result"]["assignments"][0];
    if assignment["state"] != "handed_back" {
        let tree = real.state.copy(1, writer).join("tree");
        panic!(
            "not handed back: {shown}\nrefusals: {:?}\ndenied: {:?}\ncopy: {} / {}\nagent: {}",
            real.records(RecordKind::Refusal),
            real.records(RecordKind::PermissionDenied),
            git(&tree, &["status", "--porcelain"]),
            git(&tree, &["log", "--oneline", "-3"]),
            std::fs::read_to_string(&log).unwrap_or_default(),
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
    let team = real.store().teams().unwrap()[0].id.get();
    assert_eq!(
        git(
            &project,
            &["rev-parse", &format!("refs/descant/{team}/1/{commit}")]
        ),
        commit
    );
    assert_eq!(git(&project, &["rev-parse", &format!("{commit}^")]), base);
    assert_eq!(git(&project, &["rev-parse", "HEAD"]), base);
    assert_eq!(git(&project, &["status", "--porcelain"]), "");
    assert!(!project.join("src").exists());

    let accepted = call(
        &mut c,
        "decide",
        json!({"assignment": 1, "decision": "accept", "candidate": 1}),
    );
    assert_eq!(accepted["result"]["state"], "accepted", "{accepted}");
    assert_eq!(git(&project, &["rev-parse", "HEAD"]), base);
}
