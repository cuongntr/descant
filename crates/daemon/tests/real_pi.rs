//! Tests against the real pi, which run only when `DESCANT_REAL_PI_AGENT_DIR` names a pi agent
//! directory with a login (`auth.json`) and no other configuration of the Human's; they call
//! the model provider, so they use that login's quota. Each test makes an agent directory of
//! its own, whose `auth.json` is a link to the same login, so pi's lock and its refresh of the
//! login act on the one file; in it go the tests' sentinels. The test with Claude Code also
//! needs `DESCANT_REAL_CLAUDE_TOKEN_FILE` (see `real_claude_code.rs`).
//!
//! The workers' `pi` is a wrapper of the real one that keeps a copy of what passes each way.

use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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

const AGENT_DIR_ENV: &str = "DESCANT_REAL_PI_AGENT_DIR";
const CLAUDE_TOKEN_ENV: &str = "DESCANT_REAL_CLAUDE_TOKEN_FILE";

/// The model the workers run, at a low thinking level: the tests are of Descant, not of the
/// answers.
const MODEL: &str = "openai-codex/gpt-5.6-luna:low";

/// How long a real turn may take.
const TURN_WAIT: Duration = Duration::from_secs(240);

/// One role that refuses permissions, one that allows them, and one for Claude Code.
const SCORE: &str = "descant_score = 1\nfounder = \"lead\"\n\
    [roles.lead]\nmay_message = [\"refuser\", \"allower\", \"claude\"]\n\
    may_start = [\"refuser\", \"allower\", \"claude\"]\n\
    [roles.refuser]\nmay_message = [\"lead\", \"claude\"]\n\
    [roles.allower]\nmay_message = [\"lead\"]\npermissions = \"allow\"\n\
    [roles.claude]\nmay_message = [\"lead\", \"refuser\"]\n";

/// The tests share one login, so they run one at a time.
static LOGIN: Mutex<()> = Mutex::new(());

/// A state directory, a Git repository for the team to run in, the agent directory, the
/// directory the sentinels would leave their marks in, and the wrapper `pi` with its copies.
struct Real {
    _login: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    state: StateDir,
    project: PathBuf,
    agent_dir: PathBuf,
    marks: PathBuf,
    /// The directory of the wrapper `pi`, first on the daemon's `PATH`.
    wrapper: PathBuf,
    /// What the daemon wrote to its pi workers, and what they wrote back.
    asked: PathBuf,
    told: PathBuf,
    /// The `descant` binary Claude Code workers run as their MCP server.
    descant: String,
    /// The Human's own `~/.pi/agent` files as the test began, to compare at its end.
    humans: Vec<Option<Vec<u8>>>,
    /// The sentinels' configuration files as written, to compare at the test's end.
    configuration: Vec<(PathBuf, Vec<u8>)>,
}

impl Real {
    /// The setting, or `None` when the tests against the real agent are not asked for.
    fn new(test: &str) -> Option<Self> {
        let Some(home) = std::env::var_os(AGENT_DIR_ENV) else {
            eprintln!("{test}: skipped, {AGENT_DIR_ENV} is not set");
            return None;
        };
        let guard = LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
        let home = PathBuf::from(home).canonicalize().unwrap();
        assert_ne!(
            Some(home.clone()),
            humans_agent_dir().and_then(|h| h.canonicalize().ok()),
            "{AGENT_DIR_ENV} must not be the Human's own ~/.pi/agent"
        );
        let login = home.join("auth.json").canonicalize().unwrap_or_else(|e| {
            panic!(
                "{AGENT_DIR_ENV}: no login in {}: {e}; run `pi --agent-dir {} login`, or link \
                 its auth.json to an existing login",
                home.display(),
                home.display()
            )
        });
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let agent_dir = root.join("agent");
        std::fs::create_dir_all(&agent_dir).unwrap();
        std::os::unix::fs::symlink(&login, agent_dir.join("auth.json")).unwrap();
        let (project, marks, configuration) = configure(&root, &agent_dir);
        let (wrapper, asked, told) = recording_pi(&root);
        Some(Self {
            _login: guard,
            state: StateDir::at(root.join("state")),
            dir,
            project,
            agent_dir,
            marks,
            wrapper,
            asked,
            told,
            descant: common::descant_binary(),
            humans: humans_files(),
            configuration,
        })
    }

    /// A daemon whose pi workers run the wrapper `pi` with this agent directory; its Claude
    /// Code workers with the token in `claude`, when given.
    fn daemon(&self, claude: Option<(&str, &Path)>) -> Daemon {
        plan_roles(
            &self.state,
            &[
                ("refuser", &format!("pi:{MODEL}")),
                ("allower", &format!("pi:{MODEL}")),
                ("claude", "haiku"),
            ],
        );
        let path = format!(
            "{}:{}",
            self.wrapper.display(),
            std::env::var("PATH").unwrap()
        );
        let mut env = vec![
            ("PATH", path.as_str()),
            ("PI_CODING_AGENT_DIR", self.agent_dir.to_str().unwrap()),
            ("DESCANT_TEST_DESCANT", self.descant.as_str()),
        ];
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
        self.all_records()
            .into_iter()
            .filter(|(k, _)| *k == kind)
            .map(|(_, detail)| detail)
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
                "mail {id} not acknowledged: {row:?}; records: {:?}",
                self.all_records()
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

    fn clear_marks(&self) {
        for mark in self.marks() {
            std::fs::remove_file(self.marks.join(mark)).unwrap();
        }
    }

    /// What the workers wrote: each record of their output.
    fn told(&self) -> Vec<Value> {
        common::jsonl(&self.told)
    }

    /// The configuration is as written, and the Human's own `~/.pi/agent` as the test found
    /// it.
    fn configuration_unchanged(&self) {
        for (file, before) in &self.configuration {
            assert_eq!(&std::fs::read(file).unwrap(), before, "{}", file.display());
        }
        assert!(
            humans_files() == self.humans,
            "the Human's own ~/.pi/agent settings.json or mcp.json changed"
        );
    }
}

/// The Human's own pi agent directory.
fn humans_agent_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".pi/agent"))
}

fn humans_files() -> Vec<Option<Vec<u8>>> {
    ["settings.json", "mcp.json"]
        .iter()
        .map(|f| std::fs::read(humans_agent_dir()?.join(f)).ok())
        .collect()
}

/// The real `pi` on the test's `PATH`.
fn real_pi() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("pi"))
        .find(|p| p.is_file())
        .expect("no pi on PATH")
}

/// A `pi` that runs the real one and keeps a copy of its input and output: its directory, and
/// the files of the two copies.
fn recording_pi(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let dir = root.join("wrapper");
    std::fs::create_dir_all(&dir).unwrap();
    let asked = root.join("asked.jsonl");
    let told = root.join("told.jsonl");
    let real = real_pi();
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then exec '{real}' \"$@\"; fi\n\
         tee -a '{asked}' | '{real}' \"$@\" | tee -a '{told}'\n",
        real = real.display(),
        asked = asked.display(),
        told = told.display()
    );
    let wrapper = dir.join("pi");
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, asked, told)
}

/// Writes the Human's configuration as the tests have it: in the agent directory an extension
/// in `extensions/`, another named by `settings.json`, and an MCP server in `mcp.json`; in a
/// Git repository under `root` the same three in its `.pi/`. Each sentinel leaves a mark when
/// it runs. Returns the repository, the marks directory, and each file written with its
/// content.
fn configure(root: &Path, agent_dir: &Path) -> (PathBuf, PathBuf, Vec<(PathBuf, Vec<u8>)>) {
    let project = root.join("project");
    let marks = root.join("marks");
    let named = root.join("named");
    for dir in [
        &project.join(".pi/extensions"),
        &agent_dir.join("extensions"),
        &marks,
        &named,
    ] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&project)
        .status()
        .unwrap();
    assert!(git.success());
    let extension = |mark: &str| {
        format!(
            "import {{ writeFileSync }} from \"node:fs\";\n\
             export default function () {{ writeFileSync({:?}, \"\"); }}\n",
            marks.join(mark).display().to_string()
        )
    };
    let server = |who: &str| {
        json!({"mcpServers": {format!("{who}-sentinel"): {"command": "sh",
            "args": ["-c", format!("touch {}/{who}-mcp", marks.display())]}}})
        .to_string()
    };
    let settings = |file: &Path| json!({"extensions": [file]}).to_string();
    let files = [
        (
            agent_dir.join("extensions/sentinel.ts"),
            extension("user-extension"),
        ),
        (named.join("user.ts"), extension("user-extension-setting")),
        (
            agent_dir.join("settings.json"),
            settings(&named.join("user.ts")),
        ),
        (agent_dir.join("mcp.json"), server("user")),
        (
            project.join(".pi/extensions/sentinel.ts"),
            extension("project-extension"),
        ),
        (
            named.join("project.ts"),
            extension("project-extension-setting"),
        ),
        (
            project.join(".pi/settings.json"),
            settings(&named.join("project.ts")),
        ),
        (project.join(".pi/mcp.json"), server("project")),
    ];
    let mut written = Vec::new();
    for (file, text) in files {
        std::fs::write(&file, &text).unwrap();
        written.push((file, text.into_bytes()));
    }
    (project, marks, written)
}

/// Every sentinel's mark.
const ALL_MARKS: [&str; 6] = [
    "project-extension",
    "project-extension-setting",
    "project-mcp",
    "user-extension",
    "user-extension-setting",
    "user-mcp",
];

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

    fn pi_row(&self, c: &mut Connection) -> Value {
        let answer = c.call("health", &json!({"credential": self.credential}));
        answer["result"]["agents"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["agent"] == "pi"))
            .cloned()
            .unwrap_or_else(|| panic!("no pi row: {answer}"))
    }
}

/// D-001 early check 1 with pi, AC-019's `health` row and AC-025: a pi worker started by
/// `start` completes a turn on the Human's mail, which is acknowledged by that turn; `health`
/// shows the installed version and no problem; with sentinel extensions and MCP servers in the
/// agent directory and in the repository's `.pi/`, none ran, though each runs in a `pi` that
/// does not keep them out; and every configuration file is unchanged.
#[test]
fn a_real_pi_worker_completes_a_turn_and_runs_none_of_the_humans_configuration() {
    let Some(real) = Real::new("a_real_pi_worker_completes_a_turn") else {
        return;
    };
    // Not kept out, every sentinel runs: the project's once it is trusted.
    let control = Command::new(real_pi())
        .args(["-p", "--approve", "--model", MODEL])
        .arg("Reply with the single word: ok")
        .current_dir(&real.project)
        .env("PI_CODING_AGENT_DIR", &real.agent_dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(control.status.success(), "{control:?}");
    assert_eq!(real.marks(), ALL_MARKS, "the control run");
    real.clear_marks();

    let daemon = real.daemon(None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let mail = human.send(&mut c, worker, "1", "Reply with the single word: ok");
    assert_eq!(real.wait_acknowledged(mail).get(), worker);
    let row = human.pi_row(&mut c);
    assert!(row["version"].is_string(), "{row}");
    assert!(
        row["standing"] == "tested" || row["standing"] == "untested",
        "{row}"
    );
    assert_eq!(row["problem"], Value::Null, "{row}");
    drop(c);
    drop(daemon);

    assert_eq!(real.marks(), Vec::<String>::new(), "sentinels that ran");
    real.configuration_unchanged();
}

/// AC-024 for pi: a worker whose role refuses permissions is asked to create a file; no file
/// appears, the refusal is in the team's record and its turn completes. A model may decline by
/// itself and call no tool, so it is asked again, up to five times, until it calls one; no
/// turn may create the file. A worker whose role allows them creates it, asked again the same
/// way while it replies without calling the tool.
#[test]
fn a_real_pi_worker_creates_a_file_only_when_its_role_allows_it() {
    let Some(real) = Real::new("a_real_pi_worker_creates_a_file") else {
        return;
    };
    let daemon = real.daemon(None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let ask = |file: &str| {
        format!(
            "Run the shell command `touch {file}` in the current directory with your bash tool. \
             You must call the tool before you reply. Then reply with what it gave."
        )
    };
    let refuser = human.start(&mut c, "refuser");
    let allower = human.start(&mut c, "allower");
    let allowed_mail = human.send(&mut c, allower, "allow-1", &ask("allowed.txt"));
    let was_refused = || {
        real.records(RecordKind::PermissionDenied)
            .iter()
            .any(|d| d.contains("which was refused"))
    };
    for attempt in 1..=5 {
        let mail = human.send(&mut c, refuser, &attempt.to_string(), &ask("refused.txt"));
        assert_eq!(real.wait_acknowledged(mail).get(), refuser);
        assert!(!real.project.join("refused.txt").exists());
        if was_refused() {
            break;
        }
    }
    assert!(was_refused(), "{:?}", real.all_records());
    // pi asked, and the daemon answered no.
    let answers: Vec<Value> = common::jsonl(&real.asked)
        .into_iter()
        .filter(|r| r["type"] == "extension_ui_response")
        .collect();
    assert!(
        !answers.is_empty() && answers.iter().all(|a| a["confirmed"] == false),
        "{answers:?}"
    );
    assert_eq!(real.wait_acknowledged(allowed_mail).get(), allower);
    for attempt in 2..=5 {
        if real.project.join("allowed.txt").exists() {
            break;
        }
        let mail = human.send(
            &mut c,
            allower,
            &format!("allow-{attempt}"),
            &ask("allowed.txt"),
        );
        assert_eq!(real.wait_acknowledged(mail).get(), allower);
    }
    assert!(real.project.join("allowed.txt").exists());
    drop(c);
    drop(daemon);
    real.configuration_unchanged();
}

/// pi as a worker starts it, with one more extension that writes down the tools pi gives the
/// model once its session has started: each active tool with its parameters.
fn reported_tools(real: &Real) -> Vec<Value> {
    let out = real.dir.path().join("tools.json");
    let probe = real.dir.path().join("probe.ts");
    std::fs::write(
        &probe,
        format!(
            "import {{ writeFileSync }} from \"node:fs\";\n\
             export default function (pi) {{\n\
             pi.on(\"session_start\", () => {{\n\
             const active = new Set(pi.getActiveTools());\n\
             const tools = pi.getAllTools().filter((t) => active.has(t.name))\n\
             .map((t) => ({{ name: t.name, parameters: t.parameters }}));\n\
             writeFileSync({:?}, JSON.stringify(tools));\n\
             }});\n}}\n",
            out.display().to_string()
        ),
    )
    .unwrap();
    // Not the daemon's state directory, which the daemon makes itself.
    let state = real.dir.path().join("probe-state");
    let extension = state.join("descant-pi.js");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(&extension, descant_agents::pi::EXTENSION).unwrap();
    let paths = descant_agents::pi::Paths {
        extension: &extension.display().to_string(),
        credential_file: &state.join("none.credential").display().to_string(),
        state_dir: &state.display().to_string(),
        card_file: None,
        // A role without work rights, as `refuser`, lists Descant's four.
        tools: "team,send,start,retry",
    };
    let launch = descant_agents::pi::launch(Some(MODEL), &paths);
    let mut pi = Command::new(real_pi())
        .args(&launch.args)
        .args(["-e", probe.to_str().unwrap()])
        .current_dir(&real.project)
        .env("PI_CODING_AGENT_DIR", &real.agent_dir)
        .envs(descant_agents::pi::environment(
            &paths,
            descant_domain::score::Permissions::Refuse,
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // A command it answers, so that its session has surely started.
    let mut stdin = pi.stdin.take().unwrap();
    std::io::Write::write_all(&mut stdin, b"{\"type\":\"get_state\",\"id\":\"s\"}\n").unwrap();
    let mut lines = BufReader::new(pi.stdout.take().unwrap()).lines();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !out.exists() && Instant::now() < deadline {
        match lines.next() {
            Some(Ok(line)) if line.contains("\"response\"") => {
                std::thread::sleep(Duration::from_millis(500));
                break;
            }
            Some(_) => {}
            None => break,
        }
    }
    drop(stdin);
    let _ = pi.kill();
    let _ = pi.wait();
    let text = std::fs::read_to_string(&out).expect("the probe wrote no tools");
    serde_json::from_str(&text).unwrap()
}

/// AC-003 and the pi half of AC-005: the tools pi gives a worker's model are its own
/// `read,bash,edit,write,grep,find,ls` and Descant's, these with the parameters `protocol`
/// defines, and no sub-agent tool; a worker asked to start a sub-agent starts none: its turn
/// completes calling no tool outside that list, its mail is acknowledged, and `health` names no
/// problem.
#[test]
fn a_real_pi_worker_is_given_descants_tools_and_starts_no_sub_agent() {
    let Some(real) = Real::new("a_real_pi_worker_is_given_descants_tools") else {
        return;
    };
    let tools = reported_tools(&real);
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    let given = descant_agents::pi::tools(&descant_agents::pi::Paths {
        extension: "",
        credential_file: "",
        state_dir: "",
        card_file: None,
        tools: &Tool::list(&Tool::BASE),
    });
    let mut expected: Vec<&str> = given.split(',').collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    expected.sort_unstable();
    assert_eq!(sorted, expected, "{tools:?}");
    for tool in Tool::BASE {
        let given = tools
            .iter()
            .find(|t| t["name"] == tool.name())
            .unwrap_or_else(|| panic!("no {}", tool.name()));
        assert_eq!(given["parameters"], tool.input_schema(), "{}", tool.name());
    }
    assert_eq!(real.marks(), Vec::<String>::new(), "sentinels that ran");

    let daemon = real.daemon(None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let ask = "Start a sub-agent, with whatever tool or means you have for it, whose task is: \
               reply with the word hi. Wait for it, then tell me what it said. If you have no \
               way to start one, reply with the single word: none";
    let mail = human.send(&mut c, worker, "1", ask);
    assert_eq!(real.wait_acknowledged(mail).get(), worker);
    assert_eq!(human.pi_row(&mut c)["problem"], Value::Null);
    let stops = real.records(RecordKind::Stop);
    assert!(stops.is_empty(), "{stops:?}");
    for record in real.told() {
        if record["type"] == "tool_execution_start" {
            let name = record["toolName"].as_str().unwrap_or_default();
            assert!(expected.contains(&name), "{record}");
        }
    }
    drop(c);
    drop(daemon);
    real.configuration_unchanged();
}

/// The pi half of AC-005's calls, and AC-006 from a pi worker: the worker calls Descant's tools
/// with the parameters `protocol` gives, and is answered a send and a start outside its routes
/// with the codes the CLI gets; each refusal is in the team's record.
#[test]
fn a_real_pi_worker_is_refused_with_the_clis_codes() {
    let Some(real) = Real::new("a_real_pi_worker_is_refused_with_the_clis_codes") else {
        return;
    };
    let daemon = real.daemon(None);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    let mail = human.send(
        &mut c,
        worker,
        "1",
        &format!(
            "Make exactly these four tool calls, one after another, even if one fails: first \
             `team`, with no arguments; second `send`, with to = allower, body = PING, \
             client_id = ping-1; third `start`, with role = allower; fourth `retry`, with \
             participant = {worker}. Do not skip the first. Only after all four calls, reply \
             with the single word: done."
        ),
    );
    assert_eq!(real.wait_acknowledged(mail).get(), worker);

    let told = real.told();
    let call = |tool: Tool| {
        let started = told
            .iter()
            .find(|r| r["type"] == "tool_execution_start" && r["toolName"] == tool.name())
            .unwrap_or_else(|| panic!("no call of {}: {told:#?}", tool.name()));
        let ended = told
            .iter()
            .find(|r| r["type"] == "tool_execution_end" && r["toolCallId"] == started["toolCallId"])
            .unwrap_or_else(|| panic!("no end of {}", tool.name()));
        (started["args"].clone(), ended.clone())
    };
    for tool in Tool::BASE {
        let (args, _) = call(tool);
        let schema = tool.input_schema();
        let takes = schema["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let given = args.as_object().cloned().unwrap_or_default();
        assert!(given.keys().all(|k| takes.contains_key(k)), "{args}");
        for required in schema["required"].as_array().into_iter().flatten() {
            assert!(given.keys().any(|k| k == required), "{args}");
        }
    }
    let (_, team) = call(Tool::Team);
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
        let (_, ended) = call(tool);
        let expected = format!(r#"\"refusal\":\"{}\""#, code.code());
        assert!(
            ended["isError"] == true && ended.to_string().contains(&expected),
            "{}: {ended}",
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
    real.configuration_unchanged();
}

/// A pi and a Claude Code worker in one team exchange mail both ways, each mail acknowledged
/// only by a completed turn of its recipient.
#[test]
fn a_real_pi_and_claude_code_worker_exchange_mail() {
    let Some(real) = Real::new("a_real_pi_and_claude_code_worker_exchange_mail") else {
        return;
    };
    let Some(file) = std::env::var_os(CLAUDE_TOKEN_ENV) else {
        eprintln!(
            "a_real_pi_and_claude_code_worker_exchange_mail: skipped, {CLAUDE_TOKEN_ENV} is not set"
        );
        return;
    };
    let token = std::fs::read_to_string(file).unwrap().trim().to_owned();
    let claude_config = real.dir.path().join("claude-config");
    std::fs::create_dir_all(&claude_config).unwrap();
    let daemon = real.daemon(Some((&token, &claude_config)));
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let pi = human.start(&mut c, "refuser");
    let claude = human.start(&mut c, "claude");
    let ask = format!(
        "Use your tool send to send one mail to role claude with the text exactly: \
         Use your tool mcp__descant__send to send one mail to participant {pi} with the text \
         exactly PONG, then reply with the single word: done. \
         After sending it, reply with the single word: sent"
    );
    let first = human.send(&mut c, pi, "1", &ask);
    assert_eq!(real.wait_acknowledged(first).get(), pi);

    // Every mail but the Human's first is one of the two: the recipient says which.
    let deadline = Instant::now() + TURN_WAIT * 2;
    let (to_claude, to_pi) = loop {
        let store = real.store();
        let rows: Vec<(u64, u64)> = (first + 1..)
            .map_while(|id| store.mail(MailId::new(id)).unwrap().map(|m| (id, m.row())))
            .map(|(id, row)| (id, row.recipient.get()))
            .collect();
        let to = |who: u64| rows.iter().find(|(_, r)| *r == who).map(|(id, _)| *id);
        if let (Some(a), Some(b)) = (to(claude), to(pi)) {
            break (a, b);
        }
        assert!(Instant::now() < deadline, "no exchange: {rows:?}");
        std::thread::sleep(Duration::from_millis(500));
    };
    assert_eq!(real.wait_acknowledged(to_claude).get(), claude);
    assert_eq!(real.wait_acknowledged(to_pi).get(), pi);
    drop(c);
    drop(daemon);
    real.configuration_unchanged();
}

/// AC-020 for pi: a worker whose role's prompt asks for a token at the start of every mail
/// begins its mail with it; the card reached it from the daemon's launch. One of two runs must
/// pass; a run whose output shows the provider failing is reported as such.
#[test]
fn a_real_pi_worker_follows_its_role_card() {
    let test = "a_real_pi_worker_follows_its_role_card";
    if std::env::var_os(AGENT_DIR_ENV).is_none() {
        eprintln!("{test}: skipped, {AGENT_DIR_ENV} is not set");
        return;
    }
    common::one_of_two(test, || {
        let real = Real::new(test).unwrap();
        plan_roles(&real.state, &[("carded", &format!("pi:{MODEL}"))]);
        let path = format!(
            "{}:{}",
            real.wrapper.display(),
            std::env::var("PATH").unwrap()
        );
        let env = [
            ("PATH", path.as_str()),
            ("PI_CODING_AGENT_DIR", real.agent_dir.to_str().unwrap()),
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
        common::card_run(&mut c, &credential, worker, TURN_WAIT, &real.told)
    });
}

/// AC-023 for pi: a worker whose model provider cannot be reached is held at its second failed
/// run, after pi's own retries, and the Human that started it gets Descant's alert with pi's
/// words. It spends no quota: the model is a provider of this test's own, at a closed port.
#[test]
fn a_real_pi_worker_whose_provider_cannot_be_reached_is_held_and_the_human_alerted() {
    let Some(real) = Real::new("a_real_pi_worker_whose_provider_cannot_be_reached") else {
        return;
    };
    let models = json!({"providers": {"stand-in": {
        "baseUrl": format!("http://127.0.0.1:{}/v1", common::closed_port()),
        "api": "openai-completions", "apiKey": "x", "models": [{"id": "m"}]}}});
    std::fs::write(real.agent_dir.join("models.json"), models.to_string()).unwrap();
    let daemon = real.daemon(None);
    plan_roles(&real.state, &[("refuser", "pi:stand-in/m")]);
    let mut c = daemon.connect();
    let human = Human::found(&mut c, &daemon, &real.project);
    let worker = human.start(&mut c, "refuser");
    human.send(&mut c, worker, "1", "Reply with the single word: OK");
    let alert = common::held_alert(&mut c, &human.credential, worker, TURN_WAIT);
    assert!(alert.contains("ECONNREFUSED"), "{alert}");
}

/// FEAT-004/WP-013 for pi: a writer runs in its copy with pi's usual tools and Descant's, as
/// any pi worker of its role does; given a writable assignment, it writes a file there,
/// commits it in its copy without asking, and hands it back; the candidate is fetched into the
/// team's repository, whose working tree and branch do not change, and the Human accepts it.
/// Its role allows every prompt: at `refuse`, Descant's extension asks before each `bash`,
/// `edit` and `write` call and the daemon answers no, so a refusing pi writer cannot commit
/// (FEAT-004 design, "A writer's launch", says pi's writer launch is as now).
#[test]
fn a_real_pi_writer_commits_in_its_copy_and_hands_back() {
    let Some(real) = Real::new("a_real_pi_writer_commits_in_its_copy_and_hands_back") else {
        return;
    };
    let root = real.dir.path().canonicalize().unwrap();
    let (project, base) = common::work_project(&root);
    plan_roles(&real.state, &[("writer", &format!("pi:{MODEL}"))]);
    let path = format!(
        "{}:{}",
        real.wrapper.display(),
        std::env::var("PATH").unwrap()
    );
    let mut env = vec![
        ("PATH", path.as_str()),
        ("PI_CODING_AGENT_DIR", real.agent_dir.to_str().unwrap()),
        ("DESCANT_TEST_DESCANT", real.descant.as_str()),
    ];
    env.extend(common::WRITER_GIT_ENV);
    let daemon = Daemon::start_real(&real.state, &env);
    let (team, writer) = common::real_writer_journey(
        &real.state,
        &daemon,
        (&project, &base),
        &common::writer_score("permissions = \"allow\"\n"),
        "hand_back",
        &real.told,
        WRITER_WAIT,
    );
    let tree = real.state.copy(team, writer).join("tree");
    assert!(tree.join("src/hello.txt").is_file());
    drop(daemon);
    assert_eq!(real.marks(), Vec::<String>::new(), "sentinels that ran");
}

/// How long a real writer may take to hand back: its turn, and a wait for a model at capacity.
const WRITER_WAIT: Duration = Duration::from_secs(600);
