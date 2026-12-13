//! `descant setup` and its removal for Claude Code (FEAT-003/WP-006), on a configuration
//! directory and a home of the test's own: no test reads or writes the Human's `~/.claude`.
//! A stand-in `claude` writes `.claude.json` for `claude mcp add` and `claude mcp
//! remove` as Claude Code does, counting its runs as Claude Code counts its starts, and records
//! the arguments a worker is started with.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

mod common;

use common::{Home, stderr};

/// A shell script, so that its process is named `claude` as Claude Code's is: `mcp` runs a
/// python3 program, anything else is a worker, which records its arguments, one per line.
const STAND_IN: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$1" in
--version) echo '2.1.337 (Claude Code)'; exit 0 ;;
mcp) HERE="$here" exec python3 - "$@" <<'PY'
import json, os, sys
args = sys.argv[1:]
config = os.environ.get("CLAUDE_CONFIG_DIR")
path = os.path.join(config, ".claude.json") if config else os.path.join(os.environ["HOME"], ".claude.json")
try:
    with open(path) as f:
        data = json.load(f)
except FileNotFoundError:
    data = {}
data["numStartups"] = data.get("numStartups", 0) + 1
servers = data.setdefault("mcpServers", {})
if args[1] == "add":
    assert args[2:6] == ["--scope", "user", "descant", "--"], args
    if "descant" in servers:
        sys.exit("MCP server descant already exists in user config")
    servers["descant"] = {"type": "stdio", "command": args[6], "args": args[7:], "env": {}}
elif args[1] == "remove":
    assert args[2:5] == ["--scope", "user", "descant"], args
    if "descant" not in servers:
        sys.exit("No MCP server found with name: descant")
    del servers["descant"]
with open(path, "w") as f:
    json.dump(data, f, indent=2)
with open(os.path.join(os.environ["HERE"], "mcp-calls"), "a") as f:
    f.write(args[1] + "\n")
PY
;;
esac
printf '%s\n' "$@" > "$here/worker-args.tmp" && mv "$here/worker-args.tmp" "$here/worker-args"
cat >/dev/null
"#;

/// The Human's `settings.json` before setup: their own hook and settings, as they wrote them.
const SETTINGS: &str = "{\n    \"model\": \"opus\",\n    \"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"notify-send done\"}]}]}\n}\n";

/// The Human's `.claude.json` before setup: Claude Code's counter and another server.
const CLAUDE_JSON: &str = r#"{"numStartups": 3, "mcpServers": {"other": {"type": "stdio", "command": "other", "args": []}}}"#;

const EVENTS: [(&str, bool); 5] = [
    ("SessionStart", false),
    ("UserPromptSubmit", false),
    ("Stop", false),
    ("Stop", true),
    ("SessionEnd", false),
];

/// A `descant` home with Claude Code's configuration directory and the Human's home beside it.
struct World {
    home: Home,
    dir: tempfile::TempDir,
    config: Option<PathBuf>,
    /// `CODEX_HOME`, when the test has Codex.
    codex: Option<PathBuf>,
    /// `PI_CODING_AGENT_DIR`, when the test has pi.
    pi: Option<PathBuf>,
}

impl World {
    /// Claude Code with `CLAUDE_CONFIG_DIR` set, holding the Human's files.
    fn new() -> Self {
        let world = Self::bare(true);
        let config = world.config.clone().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("settings.json"), SETTINGS).unwrap();
        std::fs::write(config.join(".claude.json"), CLAUDE_JSON).unwrap();
        world
    }

    fn bare(config_dir: bool) -> Self {
        let home = Home::new();
        home.claude(STAND_IN);
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("home")).unwrap();
        let config = config_dir.then(|| dir.path().join("claude-config"));
        Self {
            home,
            dir,
            config,
            codex: None,
            pi: None,
        }
    }

    /// The stand-ins' folder, then the system's.
    fn path(&self) -> String {
        format!("{}:/usr/bin:/bin", self.home.bin.display())
    }

    fn user_home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn settings_path(&self) -> PathBuf {
        match &self.config {
            Some(config) => config.join("settings.json"),
            None => self.user_home().join(".claude/settings.json"),
        }
    }

    fn claude_json_path(&self) -> PathBuf {
        match &self.config {
            Some(config) => config.join(".claude.json"),
            None => self.user_home().join(".claude.json"),
        }
    }

    fn settings(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.settings_path()).unwrap()).unwrap()
    }

    fn claude_json(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.claude_json_path()).unwrap()).unwrap()
    }

    fn state(&self) -> String {
        self.home.state.display().to_string()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_descant"));
        command
            .args(args)
            .env("DESCANT_STATE_DIR", &self.home.state)
            .env("DESCANT_CONFIG_DIR", &self.home.bin)
            // Only the stand-ins and the system's programs: not the Human's own `codex`.
            .env("PATH", self.path())
            .env("HOME", self.user_home())
            .env_remove("DESCANT_CRASH_AFTER")
            .env_remove("DESCANT_AGENT_WRITES")
            .env_remove("DESCANT_LISTING_HOLD")
            .env_remove("DESCANT_AGENT_SETS_SERVER")
            .env_remove("CODEX_HOME")
            .env_remove("PI_CODING_AGENT_DIR")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match &self.config {
            Some(config) => command.env("CLAUDE_CONFIG_DIR", config),
            None => command.env_remove("CLAUDE_CONFIG_DIR"),
        };
        if let Some(codex) = &self.codex {
            command.env("CODEX_HOME", codex);
        }
        if let Some(pi) = &self.pi {
            command.env("PI_CODING_AGENT_DIR", pi);
        }
        command
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut command = self.command(args);
        command.envs(env.iter().copied());
        wait(command.spawn().unwrap(), args)
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args, &[]);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        String::from_utf8(out.stdout).unwrap()
    }

    /// The files setup may change, byte for byte, and whether the state directory holds the key
    /// and the backups.
    fn snapshot(&self) -> (Option<Vec<u8>>, Option<Vec<u8>>, bool, bool) {
        (
            std::fs::read(self.settings_path()).ok(),
            std::fs::read(self.claude_json_path()).ok(),
            self.home.state.join("attended.key").exists(),
            self.home.state.join("setup-backup").exists(),
        )
    }

    /// The hook commands of Descant's in `settings.json`, by event.
    fn descant_hooks(&self) -> Vec<(String, String)> {
        let mut found = Vec::new();
        for (event, groups) in self.settings()["hooks"].as_object().into_iter().flatten() {
            for group in groups.as_array().unwrap() {
                for hook in group["hooks"].as_array().unwrap() {
                    let command = hook["command"].as_str().unwrap();
                    if command.contains(" hook claude-code ") {
                        found.push((event.clone(), command.to_owned()));
                    }
                }
            }
        }
        found.sort();
        found
    }

    /// Setup's entries are all there, each once, and the key.
    fn assert_set_up(&self) {
        let descant = env!("CARGO_BIN_EXE_descant");
        let state = self.state();
        let mut expected: Vec<(String, String)> = EVENTS
            .iter()
            .map(|(event, wait)| {
                let wait = if *wait { " --wait" } else { "" };
                (
                    (*event).to_owned(),
                    format!("{descant} hook claude-code {event}{wait} --state-dir {state}"),
                )
            })
            .collect();
        expected.sort();
        assert_eq!(self.descant_hooks(), expected);
        let waiter = self.settings()["hooks"]["Stop"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["hooks"].as_array().unwrap().clone())
            .find(|hook| hook["command"].as_str().unwrap().contains("--wait"))
            .unwrap();
        assert_eq!(waiter["async"], json!(true));
        assert_eq!(waiter["asyncRewake"], json!(true));
        assert_eq!(waiter["timeout"], json!(7200));
        assert_eq!(
            self.claude_json()["mcpServers"]["descant"],
            json!({"type": "stdio", "command": descant,
                   "args": ["mcp", "--attended", "--state-dir", state], "env": {}})
        );
        let key = self.home.state.join("attended.key");
        let mode = std::fs::metadata(&key).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read_to_string(&key).unwrap().len(), 64);
    }

    /// Removal left the Human's files as they were, apart from Claude Code's own counter.
    fn assert_removed(&self) {
        assert_eq!(
            std::fs::read(self.settings_path()).unwrap(),
            SETTINGS.as_bytes()
        );
        let mut claude_json = self.claude_json();
        let mut before: Value = serde_json::from_str(CLAUDE_JSON).unwrap();
        claude_json.as_object_mut().unwrap().remove("numStartups");
        before.as_object_mut().unwrap().remove("numStartups");
        assert_eq!(claude_json, before);
        assert!(!self.home.state.join("attended.key").exists());
        assert!(!self.home.state.join("setup-backup").exists());
    }

    fn mcp_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.home.bin.join("mcp-calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

fn wait(mut child: std::process::Child, args: &[&str]) -> Output {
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

/// AC-012, AC-003 and AC-008: setup and removal without `--yes` change nothing and list what
/// they would; setup states AC-008's statements; setup twice changes nothing the second time;
/// removal leaves each file as it was, apart from Claude Code's own counter, which it lists.
#[test]
fn setup_lists_then_sets_up_once_and_removal_puts_everything_back() {
    let world = World::new();
    let before = world.snapshot();

    let listed = world.ok(&["setup"]);
    assert_eq!(
        world.snapshot(),
        before,
        "setup without --yes changed a file"
    );
    let descant = env!("CARGO_BIN_EXE_descant");
    for said in [
        "adds the hook entries",
        "adds the MCP server `descant` through `claude mcp add --scope user`",
        &format!(
            "{descant} hook claude-code Stop --wait --state-dir {}",
            world.state()
        ),
        &format!("{descant} mcp --attended --state-dir {}", world.state()),
        "the registration key, written (0600)",
        "Nothing was changed",
        // AC-008, each statement.
        "Descant runs as your user",
        "Isolation level `none` prevents nothing",
        // AC-010 of FEAT-004: what `worktree` does not prevent, and whose code verification runs.
        "Isolation level `worktree` contains nothing either: a writer at that level works in a \
         copy of its own, but can write anywhere you can, the team's repository and other copies \
         included. A lease and a scope prevent collisions between cooperating writers, and the \
         checks at handback detect what a writer changed in its own copy, not elsewhere.",
        "verification runs the command the repository names in .descant/verification.toml",
        &format!("hook entries in {}", world.settings_path().display()),
        &format!(
            "the MCP server `descant` in {}",
            world.claude_json_path().display()
        ),
        "protect nothing from your own processes",
        "Mail to your session is read by it as input and can lead it to act with your rights \
         and your agent configuration",
        "also in turns a wake starts with no one present",
        "Descant does not filter mail",
    ] {
        assert!(listed.contains(said), "{said:?} not in:\n{listed}");
    }
    // AC-010 of FEAT-004: no level is called containment.
    assert!(!listed.to_lowercase().contains("containment"), "{listed}");

    world.ok(&["setup", "--yes"]);
    world.assert_set_up();
    assert_eq!(world.mcp_calls(), ["add"]);
    let set_up = world.snapshot();
    let again = world.ok(&["setup", "--yes"]);
    assert_eq!(
        world.snapshot(),
        set_up,
        "setup changed something the second time"
    );
    assert_eq!(world.mcp_calls(), ["add"]);
    assert!(
        again.contains("Descant's hook entries are there"),
        "{again}"
    );
    assert!(
        again.contains("the MCP server `descant` is there"),
        "{again}"
    );

    let listed = world.ok(&["setup", "--remove"]);
    assert_eq!(
        world.snapshot(),
        set_up,
        "removal without --yes changed a file"
    );
    for said in [
        "takes out the hook entries",
        &format!(
            "{descant} hook claude-code SessionEnd --state-dir {}",
            world.state()
        ),
        "takes out the MCP server `descant`",
        "the registration key, removed",
        "Nothing was changed",
    ] {
        assert!(listed.contains(said), "{said:?} not in:\n{listed}");
    }

    let removed = world.ok(&["setup", "--remove", "--yes"]);
    world.assert_removed();
    assert_eq!(world.mcp_calls(), ["add", "remove"]);
    assert!(
        removed.contains(&format!(
            "{}: as it was before setup",
            world.settings_path().display()
        )),
        "{removed}"
    );
    assert!(
        removed.contains(&format!(
            "{}: differs from its backup in `numStartups`",
            world.claude_json_path().display()
        )),
        "{removed}"
    );
    let again = world.ok(&["setup", "--remove", "--yes"]);
    assert!(again.contains("no hook entry of Descant's"), "{again}");
    world.assert_removed();
}

/// Without `CLAUDE_CONFIG_DIR`, setup uses `~/.claude/settings.json` and `~/.claude.json`, and
/// creates them when they are absent; removal takes away the file setup created, and leaves
/// Claude Code's own.
#[test]
fn without_a_configuration_directory_setup_uses_the_home() {
    let world = World::bare(false);
    std::fs::create_dir(world.user_home().join(".claude")).unwrap();
    world.ok(&["setup", "--yes"]);
    world.assert_set_up();
    let removed = world.ok(&["setup", "--remove", "--yes"]);
    assert!(!world.settings_path().exists());
    assert_eq!(
        world.claude_json(),
        json!({"numStartups": 2, "mcpServers": {}})
    );
    assert!(
        removed.contains("differs from its backup in `mcpServers`, `numStartups`"),
        "{removed}"
    );
}

/// Setup and removal stopped after each change, and between a backup and its file's change, and
/// run again, finish the work.
#[test]
fn setup_and_removal_stopped_at_any_point_finish_when_run_again() {
    for step in [
        "setup-backup-settings",
        "before-rename",
        "setup-settings",
        "setup-backup-claude-json",
        "setup-server",
    ] {
        let world = World::new();
        let out = world.run(&["setup", "--yes"], &[("DESCANT_CRASH_AFTER", step)]);
        assert_eq!(out.status.code(), Some(86), "{step}: {}", stderr(&out));
        world.ok(&["setup", "--yes"]);
        world.assert_set_up();
        assert_eq!(world.mcp_calls(), ["add"], "{step}");
        world.ok(&["setup", "--remove", "--yes"]);
        world.assert_removed();
    }
    for step in [
        "before-rename",
        "remove-settings",
        "remove-server",
        "remove-key",
    ] {
        let world = World::new();
        world.ok(&["setup", "--yes"]);
        let out = world.run(
            &["setup", "--remove", "--yes"],
            &[("DESCANT_CRASH_AFTER", step)],
        );
        assert_eq!(out.status.code(), Some(86), "{step}: {}", stderr(&out));
        world.ok(&["setup", "--remove", "--yes"]);
        world.assert_removed();
        assert_eq!(world.mcp_calls(), ["add", "remove"], "{step}");
    }
}

/// An entry naming this state directory found before setup, left by a removal that did not
/// finish, is not added twice, and removal takes it out and lists it as in the backup.
#[test]
fn an_entry_found_before_setup_is_taken_out_and_listed() {
    let world = World::new();
    let left = format!(
        "{} hook claude-code Stop --state-dir {}",
        env!("CARGO_BIN_EXE_descant"),
        world.state()
    );
    let mut settings = world.settings();
    settings["hooks"]["Stop"]
        .as_array_mut()
        .unwrap()
        .push(json!({"hooks": [{"type": "command", "command": left}]}));
    let with_entry = serde_json::to_string_pretty(&settings).unwrap();
    std::fs::write(world.settings_path(), &with_entry).unwrap();

    world.ok(&["setup", "--yes"]);
    world.assert_set_up();
    let removed = world.ok(&["setup", "--remove", "--yes"]);
    assert_eq!(world.descant_hooks(), Vec::<(String, String)>::new());
    assert_eq!(
        world.settings(),
        serde_json::from_str::<Value>(SETTINGS).unwrap()
    );
    assert!(
        removed.contains(&format!(
            "{}: differs from its backup in `hooks.Stop`",
            world.settings_path().display()
        )),
        "{removed}"
    );
}

/// Two setups started together run one after the other; with `--no-wait`, one refuses while
/// another runs.
#[test]
fn two_setups_started_together_run_one_after_the_other() {
    let world = World::new();
    let children: Vec<_> = (0..2)
        .map(|_| world.command(&["setup", "--yes"]).spawn().unwrap())
        .collect();
    for child in children {
        let out = wait(child, &["setup", "--yes"]);
        assert!(out.status.success(), "{}", stderr(&out));
    }
    world.assert_set_up();
    assert_eq!(world.mcp_calls(), ["add"]);

    let lock = std::fs::File::open(world.home.state.join("setup.lock")).unwrap();
    lock.lock().unwrap();
    let out = world.run(&["setup", "--remove", "--yes", "--no-wait"], &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("another setup or removal is running"),
        "{}",
        stderr(&out)
    );
    let waiting = world
        .command(&["setup", "--remove", "--yes"])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    world.assert_set_up();
    drop(lock);
    let out = wait(waiting, &["setup", "--remove", "--yes"]);
    assert!(out.status.success(), "{}", stderr(&out));
    world.assert_removed();
}

/// A `descant` server not of Descant's form, or Descant's entries naming another state
/// directory, make setup refuse Claude Code, naming the entry, and change nothing.
#[test]
fn an_entry_not_of_this_descant_makes_setup_refuse_the_agent() {
    let world = World::new();
    let mut claude_json = world.claude_json();
    claude_json["mcpServers"]["descant"] =
        json!({"type": "stdio", "command": "npx", "args": ["descant-mcp"]});
    std::fs::write(world.claude_json_path(), claude_json.to_string()).unwrap();
    let before = world.snapshot();
    let out = world.run(&["setup", "--yes"], &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("an MCP server `descant` is there and is not this Descant's"),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("npx"), "{}", stderr(&out));
    assert_eq!(world.snapshot(), before);

    let world = World::new();
    let other = format!(
        "{} hook claude-code Stop --state-dir /elsewhere/state",
        env!("CARGO_BIN_EXE_descant")
    );
    let mut settings = world.settings();
    settings["hooks"]["Stop"]
        .as_array_mut()
        .unwrap()
        .push(json!({"hooks": [{"type": "command", "command": other}]}));
    std::fs::write(world.settings_path(), settings.to_string()).unwrap();
    let before = world.snapshot();
    let out = world.run(&["setup", "--yes"], &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("is Descant's for another state directory"),
        "{}",
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("/elsewhere/state"),
        "{}",
        stderr(&out)
    );
    assert_eq!(world.snapshot(), before);
}

/// `settings.json` written by the agent between setup's first read and its final one is refused,
/// and keeps the agent's write.
#[test]
fn a_settings_file_written_while_setup_runs_is_refused() {
    let world = World::new();
    let path = world.settings_path().display().to_string();
    let out = world.run(&["setup", "--yes"], &[("DESCANT_AGENT_WRITES", &path)]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("changed while setup ran"),
        "{}",
        stderr(&out)
    );
    assert_eq!(
        std::fs::read_to_string(world.settings_path()).unwrap(),
        format!("{SETTINGS}\n")
    );
    assert_eq!(world.descant_hooks(), Vec::<(String, String)>::new());
    let config = world.config.clone().unwrap();
    let left: Vec<_> = std::fs::read_dir(&config)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        !left
            .iter()
            .any(|name| name.to_string_lossy().contains("descant-setup")),
        "{left:?}"
    );
    world.ok(&["setup", "--yes"]);
    world.assert_set_up();
}

/// INV-008: a Claude Code worker started with setup applied reads none of the Human's user
/// settings or MCP servers, so it runs none of the entries; and setup warns while a `claude`
/// process of the Human's runs.
#[test]
fn a_worker_started_with_setup_applied_runs_none_of_the_entries() {
    let world = World::new();
    world.ok(&["setup", "--yes"]);
    world.assert_set_up();
    world.ok(&["team", "found", "lead-peer"]);
    world.ok(&["start", "peer", "--agent", "claude-code"]);
    let recorded = world.home.bin.join("worker-args");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !recorded.exists() {
        assert!(Instant::now() < deadline, "the worker did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    let recorded = std::fs::read_to_string(&recorded).unwrap();
    let args: Vec<&str> = recorded.lines().collect();
    let has = |pair: [&str; 2]| args.windows(2).any(|w| w == pair);
    assert!(has(["--setting-sources", "project"]), "{args:?}");
    assert!(
        has(["--settings", r#"{"disableAllHooks": true}"#]),
        "{args:?}"
    );
    assert!(args.contains(&"--strict-mcp-config"), "{args:?}");

    let listed = world.ok(&["setup"]);
    assert!(
        listed.contains("warning: Claude Code runs (process "),
        "{listed}"
    );
    assert!(
        listed.contains("run none of it until they are started again"),
        "{listed}"
    );
    world.ok(&["daemon", "stop"]);
}

/// The Human's empty lists and objects, and an empty file, are left as they were: removal takes
/// out only what setup added.
#[test]
fn removal_leaves_the_humans_empty_entries_and_files() {
    for before in [
        "{\"hooks\": {\"Stop\": []}}\n",
        "{\"hooks\": {}}",
        "",
        "  \n",
    ] {
        let world = World::new();
        std::fs::write(world.settings_path(), before).unwrap();
        world.ok(&["setup", "--yes"]);
        world.assert_set_up();
        world.ok(&["setup", "--remove", "--yes"]);
        assert_eq!(
            std::fs::read_to_string(world.settings_path()).unwrap(),
            before,
            "{before:?}"
        );
    }
}

/// A hook of another agent naming this state directory, or one of Claude Code's under another
/// event, is not Descant's for Claude Code: setup adds its own entries beside it and removal
/// leaves it. One of Descant's that setup would not write, such as a waiter without
/// `asyncRewake`, makes setup refuse.
#[test]
fn only_claude_codes_entries_under_their_event_are_descants() {
    let world = World::new();
    let descant = env!("CARGO_BIN_EXE_descant");
    let state = world.state();
    let codex = format!("{descant} hook codex Stop --state-dir {state}");
    let misplaced = format!("{descant} hook claude-code Stop --state-dir {state}");
    let mut settings = world.settings();
    settings["hooks"]["Stop"]
        .as_array_mut()
        .unwrap()
        .push(json!({"hooks": [{"type": "command", "command": codex}]}));
    settings["hooks"]["SessionStart"] =
        json!([{"hooks": [{"type": "command", "command": misplaced}]}]);
    let before = serde_json::to_string_pretty(&settings).unwrap();
    std::fs::write(world.settings_path(), &before).unwrap();

    world.ok(&["setup", "--yes"]);
    // Setup's five, and the one under `SessionStart` (the helper counts Claude Code's only).
    let hooks = world.descant_hooks();
    assert_eq!(hooks.len(), 6, "{hooks:?}");
    world.ok(&["setup", "--remove", "--yes"]);
    assert_eq!(
        std::fs::read_to_string(world.settings_path()).unwrap(),
        before
    );

    let world = World::new();
    let waiter = format!(
        "{descant} hook claude-code Stop --wait --state-dir {}",
        world.state()
    );
    let mut settings = world.settings();
    settings["hooks"]["Stop"]
        .as_array_mut()
        .unwrap()
        .push(json!({"hooks": [{"type": "command", "command": waiter, "async": true}]}));
    std::fs::write(world.settings_path(), settings.to_string()).unwrap();
    let snapshot = world.snapshot();
    let out = world.run(&["setup", "--yes"], &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("is not as setup writes it"),
        "{}",
        stderr(&out)
    );
    assert_eq!(world.snapshot(), snapshot);
}

/// Every entry of Descant's there before setup, which then has nothing to add: the files are
/// backed up all the same, and removal lists the entries as in the backups.
#[test]
fn entries_all_there_before_setup_are_backed_up_and_listed() {
    let world = World::new();
    world.ok(&["setup", "--yes"]);
    // A removal that did not finish: the backups and the key are gone, the entries are not.
    std::fs::remove_dir_all(world.home.state.join("setup-backup")).unwrap();
    let left = world.snapshot();

    let listed = world.ok(&["setup"]);
    for backup in ["claude-code-settings.json", "claude-code-claude.json"] {
        let line = format!(
            "backed up first, once, to {}/setup-backup/{backup}",
            world.state()
        );
        assert!(listed.contains(&line), "{line:?} not in:\n{listed}");
    }
    let said = world.ok(&["setup", "--yes"]);
    assert!(said.contains("Descant's hook entries are there"), "{said}");
    assert_eq!(world.snapshot().0, left.0);
    assert!(
        world
            .home
            .state
            .join("setup-backup/claude-code-settings.json")
            .exists()
    );
    assert!(
        world
            .home
            .state
            .join("setup-backup/claude-code-claude.json")
            .exists()
    );
    let removed = world.ok(&["setup", "--remove", "--yes"]);
    assert!(
        removed.contains(&format!(
            "{}: differs from its backup in `hooks.SessionEnd`, `hooks.SessionStart`, `hooks.Stop`, `hooks.UserPromptSubmit`",
            world.settings_path().display()
        )),
        "{removed}"
    );
    assert!(
        removed.contains(&format!(
            "{}: differs from its backup in `mcpServers.descant`",
            world.claude_json_path().display()
        )),
        "{removed}"
    );
    assert_eq!(world.descant_hooks(), Vec::<(String, String)>::new());
}

/// Removal's listing names each entry as it is in the file: duplicates, and entries written by
/// another `descant` binary for this state directory.
#[test]
fn removal_lists_each_entry_as_it_is() {
    let world = World::new();
    world.ok(&["setup", "--yes"]);
    let other = format!(
        "/opt/elsewhere/descant hook claude-code Stop --state-dir {}",
        world.state()
    );
    let mut settings = world.settings();
    for _ in 0..2 {
        settings["hooks"]["Stop"]
            .as_array_mut()
            .unwrap()
            .push(json!({"hooks": [{"type": "command", "command": other}]}));
    }
    std::fs::write(world.settings_path(), settings.to_string()).unwrap();
    let listed = world.ok(&["setup", "--remove"]);
    assert_eq!(
        listed.matches(&format!("    Stop: {other}\n")).count(),
        2,
        "{listed}"
    );
    assert!(
        listed.contains("\"args\":[\"mcp\",\"--attended\",\"--state-dir\""),
        "{listed}"
    );
    world.ok(&["setup", "--remove", "--yes"]);
    assert_eq!(world.descant_hooks(), Vec::<(String, String)>::new());
    assert_eq!(
        world.settings(),
        serde_json::from_str::<Value>(SETTINGS).unwrap()
    );
}

/// A listing waits for a setup or removal that runs, and with `--no-wait` refuses, so it never
/// shows one half done; with no setup ever run it writes nothing, not even the lock.
#[test]
fn a_listing_waits_for_a_setup_that_runs() {
    let world = World::new();
    world.ok(&["setup"]);
    assert!(!world.home.state.exists());
    world.ok(&["setup", "--yes"]);

    let lock = std::fs::File::open(world.home.state.join("setup.lock")).unwrap();
    lock.lock().unwrap();
    for args in [
        &["setup", "--no-wait"][..],
        &["setup", "--remove", "--no-wait"],
    ] {
        let out = world.run(args, &[]);
        assert!(!out.status.success(), "{args:?}");
        assert!(
            stderr(&out).contains("another setup or removal is running"),
            "{}",
            stderr(&out)
        );
    }
    let waiting = world.command(&["setup", "--remove"]).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    drop(lock);
    let out = wait(waiting, &["setup", "--remove"]);
    assert!(out.status.success(), "{}", stderr(&out));
}

/// A group of the Human's, with a `matcher`, that holds an entry of Descant's keeps its keys
/// when removal takes the entry out.
#[test]
fn removal_keeps_the_humans_group_around_an_entry() {
    let world = World::new();
    let left = format!(
        "{} hook claude-code Stop --state-dir {}",
        env!("CARGO_BIN_EXE_descant"),
        world.state()
    );
    let mut settings = world.settings();
    settings["hooks"]["Stop"]
        .as_array_mut()
        .unwrap()
        .push(json!({"matcher": "x", "hooks": [{"type": "command", "command": left}]}));
    std::fs::write(world.settings_path(), settings.to_string()).unwrap();
    world.ok(&["setup", "--yes"]);
    world.ok(&["setup", "--remove", "--yes"]);
    let stop = &world.settings()["hooks"]["Stop"];
    assert_eq!(stop[1], json!({"matcher": "x", "hooks": []}), "{stop}");
}

/// A listing that read the files as a first setup began lists again once that setup has
/// ended, so it never shows a setup half done.
#[test]
fn a_listing_overtaken_by_a_first_setup_lists_again() {
    let world = World::new();
    let hold = world.dir.path().join("hold");
    let hold_text = hold.display().to_string();
    let mut listing = world.command(&["setup"]);
    listing.env("DESCANT_LISTING_HOLD", &hold_text);
    let listing = listing.spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    world.ok(&["setup", "--yes"]);
    std::fs::write(&hold, "").unwrap();
    let out = wait(listing, &["setup"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let listed = String::from_utf8(out.stdout).unwrap();
    assert!(
        listed.contains("Descant's hook entries are there"),
        "{listed}"
    );
    assert!(!listed.contains("adds the hook entries"), "{listed}");
}

/// A server `descant` that changes between removal's reading `.claude.json` and its `claude mcp
/// remove` is not removed; nor is one that appears before setup's `claude mcp add`.
#[test]
fn a_server_changed_while_setup_runs_is_left_alone() {
    let foreign = r#"{"type": "stdio", "command": "npx", "args": ["descant-mcp"]}"#;
    let world = World::new();
    world.ok(&["setup", "--yes"]);
    let out = world.run(
        &["setup", "--remove", "--yes"],
        &[("DESCANT_AGENT_SETS_SERVER", foreign)],
    );
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("the MCP server `descant` changed while setup ran"),
        "{}",
        stderr(&out)
    );
    assert_eq!(
        world.claude_json()["mcpServers"]["descant"]["command"],
        "npx"
    );
    assert_eq!(world.mcp_calls(), ["add"]);

    let world = World::new();
    let out = world.run(
        &["setup", "--yes"],
        &[("DESCANT_AGENT_SETS_SERVER", foreign)],
    );
    assert!(!out.status.success());
    assert_eq!(
        world.claude_json()["mcpServers"]["descant"]["command"],
        "npx"
    );
    assert_eq!(world.mcp_calls(), Vec::<String>::new());
}

/// A listing that has gathered everything it says, backups and key included, as a first setup
/// runs to its end, is made again after it: it never mixes the states before and after.
#[test]
fn a_whole_listing_overtaken_by_a_first_setup_is_made_again() {
    for args in [&["setup"][..], &["setup", "--remove"]] {
        let world = World::new();
        let hold = world.dir.path().join("hold");
        let mut listing = world.command(args);
        listing.env("DESCANT_LISTING_HOLD", hold.display().to_string());
        let listing = listing.spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        world.ok(&["setup", "--yes"]);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "setup waited on the listing"
        );
        std::fs::write(&hold, "").unwrap();
        let out = wait(listing, args);
        assert!(out.status.success(), "{}", stderr(&out));
        let listed = String::from_utf8(out.stdout).unwrap();
        assert!(!listed.contains("backed up first"), "{listed}");
        assert!(
            !listed.contains("the registration key, written"),
            "{listed}"
        );
        assert!(!listed.contains("adds the"), "{listed}");
        assert!(!listed.contains("no hook entry of Descant's"), "{listed}");
    }
}

/// The Human's Codex `config.toml` before setup: their model, a server of their own, comments.
const CODEX_CONFIG: &str =
    "# mine\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"other\"\nargs = []\n";

/// The Human's Codex `hooks.json` before setup: a hook of their own.
const CODEX_HOOKS: &str = "{\"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"notify-send done\"}]}]}}\n";

const CODEX_EVENTS: [&str; 5] = [
    "SessionStart",
    "UserPromptSubmit",
    "Stop",
    "Interrupt",
    "SessionEnd",
];

impl World {
    /// [`World::new`], and Codex with `CODEX_HOME` set, holding the Human's files.
    fn with_codex() -> Self {
        let mut world = Self::new();
        let codex = world.dir.path().join("codex-home");
        std::fs::create_dir(&codex).unwrap();
        std::fs::write(codex.join("config.toml"), CODEX_CONFIG).unwrap();
        std::fs::write(codex.join("hooks.json"), CODEX_HOOKS).unwrap();
        world.codex = Some(codex);
        world
    }

    fn codex_config_path(&self) -> PathBuf {
        self.codex.as_ref().unwrap().join("config.toml")
    }

    fn codex_hooks_path(&self) -> PathBuf {
        self.codex.as_ref().unwrap().join("hooks.json")
    }

    /// Codex's two files, byte for byte.
    fn codex_snapshot(&self) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        (
            std::fs::read(self.codex_config_path()).ok(),
            std::fs::read(self.codex_hooks_path()).ok(),
        )
    }

    /// The hook commands of Descant's in Codex's `hooks.json`, by event.
    fn codex_descant_hooks(&self) -> Vec<(String, String)> {
        let hooks: Value =
            serde_json::from_slice(&std::fs::read(self.codex_hooks_path()).unwrap()).unwrap();
        let mut found = Vec::new();
        for (event, groups) in hooks["hooks"].as_object().into_iter().flatten() {
            for group in groups.as_array().unwrap() {
                for hook in group["hooks"].as_array().unwrap() {
                    let command = hook["command"].as_str().unwrap();
                    if command.contains(" hook codex ") {
                        assert_eq!(hook.as_object().unwrap().len(), 2, "{hook}");
                        found.push((event.clone(), command.to_owned()));
                    }
                }
            }
        }
        found.sort();
        found
    }

    /// Codex's `config.toml`, its keys and values.
    fn codex_config(&self) -> toml_edit::DocumentMut {
        std::fs::read_to_string(self.codex_config_path())
            .unwrap()
            .parse()
            .unwrap()
    }

    /// Setup's entries for Codex are all there, each once.
    fn assert_codex_set_up(&self) {
        let descant = env!("CARGO_BIN_EXE_descant");
        let state = self.state();
        let mut expected: Vec<(String, String)> = CODEX_EVENTS
            .iter()
            .map(|event| {
                (
                    (*event).to_owned(),
                    format!("{descant} hook codex {event} --state-dir {state}"),
                )
            })
            .collect();
        expected.sort();
        assert_eq!(self.codex_descant_hooks(), expected);
        let config = self.codex_config();
        let server = config["mcp_servers"]["descant"].as_table().unwrap();
        assert_eq!(server.len(), 3, "{server}");
        assert_eq!(server["command"].as_str(), Some(descant));
        let args: Vec<&str> = server["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        assert_eq!(args, ["mcp", "--attended", "--state-dir", state.as_str()]);
        assert_eq!(
            server["default_tools_approval_mode"].as_str(),
            Some("approve")
        );
        assert_eq!(
            config["mcp_servers"]["other"]["command"].as_str(),
            Some("other")
        );
        assert_eq!(config["model"].as_str(), Some("o3"));
    }

    /// Removal left Codex's files as they were before setup.
    fn assert_codex_removed(&self) {
        assert_eq!(
            self.codex_snapshot(),
            (
                Some(CODEX_CONFIG.as_bytes().to_vec()),
                Some(CODEX_HOOKS.as_bytes().to_vec())
            )
        );
    }
}

/// AC-003, AC-008 and AC-012 for Codex: listed and changed nothing without `--yes`, the hook
/// trust stated; set up once, twice changing nothing; removal puts both files back and lists the
/// keys Codex rewrote itself.
#[test]
fn codex_is_listed_set_up_once_and_put_back_with_its_own_rewrites_listed() {
    let world = World::with_codex();
    let before = world.codex_snapshot();
    let listed = world.ok(&["setup"]);
    assert_eq!(world.codex_snapshot(), before);
    let descant = env!("CARGO_BIN_EXE_descant");
    for said in [
        "Codex:".to_owned(),
        format!(
            "{}: adds the hook entries",
            world.codex_hooks_path().display()
        ),
        format!(
            "Interrupt: {descant} hook codex Interrupt --state-dir {}",
            world.state()
        ),
        format!(
            "{}: adds the MCP server `descant`, its tools approved without asking: {descant} \
             mcp --attended --state-dir {}",
            world.codex_config_path().display(),
            world.state()
        ),
        format!(
            "backed up first, once, to {}",
            world
                .home
                .state
                .join("setup-backup/codex-config.toml")
                .display()
        ),
        format!(
            "- Setup installs code into Codex: hook entries in {}",
            world.codex_hooks_path().display()
        ),
        "`codex --dangerously-bypass-hook-trust`, which lifts Codex's trust check for every hook \
         of that session"
            .to_owned(),
    ] {
        assert!(listed.contains(&said), "{said:?} not in:\n{listed}");
    }

    world.ok(&["setup", "--yes"]);
    world.assert_set_up();
    world.assert_codex_set_up();
    // The Human's own lines are kept as they were.
    let text = std::fs::read_to_string(world.codex_config_path()).unwrap();
    assert!(text.starts_with(CODEX_CONFIG), "{text}");
    let set_up = world.codex_snapshot();
    let again = world.ok(&["setup", "--yes"]);
    assert_eq!(world.codex_snapshot(), set_up);
    assert!(
        again.contains(&format!(
            "{}: Descant's hook entries are there",
            world.codex_hooks_path().display()
        )),
        "{again}"
    );

    // Codex writes its own settings while it runs.
    let mut text = std::fs::read_to_string(world.codex_config_path()).unwrap();
    text.push_str("\n[tui]\nnotifications = true\n");
    std::fs::write(world.codex_config_path(), &text).unwrap();
    let listed = world.ok(&["setup", "--remove"]);
    assert!(
        listed.contains(&format!(
            "{}: takes out the MCP server `descant`",
            world.codex_config_path().display()
        )),
        "{listed}"
    );
    assert!(
        listed.contains(&format!(
            "SessionEnd: {descant} hook codex SessionEnd --state-dir {}",
            world.state()
        )),
        "{listed}"
    );
    let removed = world.ok(&["setup", "--remove", "--yes"]);
    assert!(
        removed.contains(&format!(
            "{}: differs from its backup in `tui`",
            world.codex_config_path().display()
        )),
        "{removed}"
    );
    assert!(
        removed.contains(&format!(
            "{}: as it was before setup",
            world.codex_hooks_path().display()
        )),
        "{removed}"
    );
    assert_eq!(
        std::fs::read(world.codex_hooks_path()).unwrap(),
        CODEX_HOOKS.as_bytes()
    );
    let config = world.codex_config();
    assert!(config.get("mcp_servers").unwrap().get("descant").is_none());
    assert_eq!(config["tui"]["notifications"].as_bool(), Some(true));
    assert_eq!(
        config["mcp_servers"]["other"]["command"].as_str(),
        Some("other")
    );
    world.assert_removed();
}

/// Codex with no files yet: setup creates both, removal takes both away.
#[test]
fn codex_files_absent_before_setup_are_absent_after_removal() {
    let mut world = World::new();
    let codex = world.dir.path().join("codex-home");
    std::fs::create_dir(&codex).unwrap();
    world.codex = Some(codex);
    world.ok(&["setup", "--yes"]);
    let config = world.codex_config();
    assert!(config["mcp_servers"]["descant"].is_table());
    assert_eq!(world.codex_descant_hooks().len(), 5);
    world.ok(&["setup", "--remove", "--yes"]);
    assert_eq!(world.codex_snapshot(), (None, None));
}

/// A `config.toml` absent before setup and written in since keeps what was written, a comment
/// included, and removal names the keys Codex added rather than the whole file.
#[test]
fn a_codex_config_absent_before_setup_keeps_what_was_written_since() {
    let mut world = World::new();
    let codex = world.dir.path().join("codex-home");
    std::fs::create_dir(&codex).unwrap();
    world.codex = Some(codex);
    world.ok(&["setup", "--yes"]);
    let mut text = std::fs::read_to_string(world.codex_config_path()).unwrap();
    text.insert_str(0, "# mine\n");
    std::fs::write(world.codex_config_path(), &text).unwrap();
    world.ok(&["setup", "--remove", "--yes"]);
    let after = std::fs::read_to_string(world.codex_config_path()).unwrap();
    assert!(after.contains("# mine"), "{after}");
    assert!(!after.contains("descant"), "{after}");

    world.ok(&["setup", "--yes"]);
    let mut text = std::fs::read_to_string(world.codex_config_path()).unwrap();
    text.push_str("\n[tui]\nnotifications = true\n");
    std::fs::write(world.codex_config_path(), &text).unwrap();
    let removed = world.ok(&["setup", "--remove", "--yes"]);
    assert!(
        removed.contains(&format!(
            "{}: differs from its backup in `tui`",
            world.codex_config_path().display()
        )),
        "{removed}"
    );
    let after = std::fs::read_to_string(world.codex_config_path()).unwrap();
    assert!(after.contains("[tui]"), "{after}");
}

/// Setup and removal stopped at each of Codex's steps, and run again, finish the work.
#[test]
fn codex_setup_and_removal_stopped_at_any_point_finish_when_run_again() {
    for step in [
        "setup-backup-codex-hooks",
        "setup-codex-hooks",
        "setup-backup-codex-config",
        "setup-codex-config",
    ] {
        let world = World::with_codex();
        let out = world.run(&["setup", "--yes"], &[("DESCANT_CRASH_AFTER", step)]);
        assert_eq!(out.status.code(), Some(86), "{step}: {}", stderr(&out));
        world.ok(&["setup", "--yes"]);
        world.assert_codex_set_up();
        world.ok(&["setup", "--remove", "--yes"]);
        world.assert_codex_removed();
    }
    for step in ["remove-codex-hooks", "remove-codex-config"] {
        let world = World::with_codex();
        world.ok(&["setup", "--yes"]);
        let out = world.run(
            &["setup", "--remove", "--yes"],
            &[("DESCANT_CRASH_AFTER", step)],
        );
        assert_eq!(out.status.code(), Some(86), "{step}: {}", stderr(&out));
        world.ok(&["setup", "--remove", "--yes"]);
        world.assert_codex_removed();
        world.assert_removed();
    }
}

/// An entry in Codex's files not of this Descant's makes setup refuse Codex, naming it, and
/// change nothing of Codex's; Claude Code is set up all the same, and the run fails.
#[test]
fn an_entry_not_of_this_descant_makes_setup_refuse_codex_alone() {
    let foreign_server = format!(
        "{CODEX_CONFIG}\n[mcp_servers.descant]\ncommand = \"npx\"\nargs = [\"descant-mcp\"]\n"
    );
    let other_state = format!(
        "{{\"hooks\": {{\"Stop\": [{{\"hooks\": [{{\"type\": \"command\", \"command\": \"{} hook \
         codex Stop --state-dir /elsewhere/state\"}}]}}]}}}}",
        env!("CARGO_BIN_EXE_descant")
    );
    for (file, text, says) in [
        ("config.toml", foreign_server.as_str(), "npx"),
        ("hooks.json", other_state.as_str(), "/elsewhere/state"),
    ] {
        let world = World::with_codex();
        std::fs::write(world.codex.as_ref().unwrap().join(file), text).unwrap();
        let before = world.codex_snapshot();
        let out = world.run(&["setup", "--yes"], &[]);
        assert!(!out.status.success(), "{file}");
        assert!(stderr(&out).contains("Codex: "), "{}", stderr(&out));
        assert!(stderr(&out).contains(says), "{}", stderr(&out));
        assert!(
            stderr(&out).contains("setup changes nothing for Codex"),
            "{}",
            stderr(&out)
        );
        assert_eq!(world.codex_snapshot(), before, "{file}");
        world.assert_set_up();
    }
}

/// Either Codex file written by the agent between setup's first read and its final one is
/// refused, and keeps the agent's write; setup run again finishes.
#[test]
fn a_codex_file_written_while_setup_runs_is_refused() {
    for file in ["hooks.json", "config.toml"] {
        let world = World::with_codex();
        let path = world.codex.as_ref().unwrap().join(file);
        let out = world.run(
            &["setup", "--yes"],
            &[("DESCANT_AGENT_WRITES", &path.display().to_string())],
        );
        assert!(!out.status.success(), "{file}");
        assert!(
            stderr(&out).contains("changed while setup ran"),
            "{}",
            stderr(&out)
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.ends_with("\n\n"),
            "{file}: the agent's write is kept: {text:?}"
        );
        assert!(
            !text.contains(" hook codex ") && !text.contains("descant"),
            "{text}"
        );
        world.ok(&["setup", "--yes"]);
        world.assert_codex_set_up();
    }
}

/// Setup warns while a `codex` process of the Human's runs: its sessions run none of the change
/// until they are started again.
#[test]
fn setup_warns_while_codex_runs() {
    let world = World::with_codex();
    let codex = world.home.bin.join("codex");
    std::fs::write(&codex, "#!/bin/sh\nsleep 30\n").unwrap();
    common::chmod(&codex, 0o755);
    let mut running = common::spawn_written(&mut Command::new(&codex));
    std::thread::sleep(Duration::from_millis(200));
    let listed = world.ok(&["setup"]);
    let _ = running.kill();
    let _ = running.wait();
    assert!(
        listed.contains("warning: Codex runs (process ")
            && listed.contains(&running.id().to_string()),
        "{listed}"
    );
}

/// A `config.toml` setup cannot add the server to, with `mcp_servers` an inline table, refuses
/// Codex before either of its files is written.
#[test]
fn a_config_setup_cannot_change_refuses_codex_with_nothing_written() {
    let world = World::with_codex();
    std::fs::write(
        world.codex_config_path(),
        "model = \"o3\"\nmcp_servers = { other = { command = \"other\" } }\n",
    )
    .unwrap();
    let before = world.codex_snapshot();
    let out = world.run(&["setup", "--yes"], &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("setup changes nothing for Codex"),
        "{}",
        stderr(&out)
    );
    assert_eq!(world.codex_snapshot(), before);
}

/// This Descant's server not as setup writes it, its tools not approved, refuses Codex; removal
/// takes it out all the same.
#[test]
fn this_descants_server_not_as_setup_writes_it_refuses_codex() {
    let world = World::with_codex();
    let server = format!(
        "{CODEX_CONFIG}\n[mcp_servers.descant]\ncommand = \"{}\"\nargs = [\"mcp\", \"--attended\", \
         \"--state-dir\", \"{}\"]\ndefault_tools_approval_mode = \"prompt\"\n",
        env!("CARGO_BIN_EXE_descant"),
        world.state()
    );
    std::fs::write(world.codex_config_path(), &server).unwrap();
    let before = world.codex_snapshot();
    let out = world.run(&["setup", "--yes"], &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("is this Descant's but not as setup writes it"),
        "{}",
        stderr(&out)
    );
    assert_eq!(world.codex_snapshot(), before);
    world.ok(&["setup", "--remove", "--yes"]);
    let config = world.codex_config();
    assert!(config["mcp_servers"].get("descant").is_none(), "{config}");
}

/// A hook of the Human's running Descant's command with more than setup writes is not
/// Descant's to take out; setup refuses Codex for it.
#[test]
fn a_codex_hook_with_more_than_setup_writes_is_left_to_the_human() {
    let world = World::with_codex();
    world.ok(&["setup", "--yes"]);
    let mut hooks: Value =
        serde_json::from_slice(&std::fs::read(world.codex_hooks_path()).unwrap()).unwrap();
    let theirs = json!({"type": "command", "timeout": 5, "command": format!(
        "{} hook codex Stop --state-dir {}", env!("CARGO_BIN_EXE_descant"), world.state())});
    hooks["hooks"]["Stop"]
        .as_array_mut()
        .unwrap()
        .push(json!({"hooks": [theirs.clone()]}));
    std::fs::write(world.codex_hooks_path(), hooks.to_string()).unwrap();
    let out = world.run(&["setup", "--yes"], &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("is not as setup writes it"),
        "{}",
        stderr(&out)
    );
    world.ok(&["setup", "--remove", "--yes"]);
    let hooks: Value =
        serde_json::from_slice(&std::fs::read(world.codex_hooks_path()).unwrap()).unwrap();
    let stop = hooks["hooks"]["Stop"].as_array().unwrap();
    assert!(
        stop.iter().any(|group| group["hooks"][0] == theirs),
        "{hooks}"
    );
    let ours = hooks.to_string().matches(" hook codex ").count();
    assert_eq!(ours, 1, "only the Human's is left: {hooks}");
}

/// A comment the Human writes in `config.toml` after setup is kept by removal.
#[test]
fn removal_keeps_what_the_human_wrote_in_codexs_config_since_setup() {
    let world = World::with_codex();
    world.ok(&["setup", "--yes"]);
    let mut text = std::fs::read_to_string(world.codex_config_path()).unwrap();
    text = text.replace("model = \"o3\"", "model = \"o3\" # since setup");
    std::fs::write(world.codex_config_path(), &text).unwrap();
    world.ok(&["setup", "--remove", "--yes"]);
    let after = std::fs::read_to_string(world.codex_config_path()).unwrap();
    assert!(after.contains("# since setup"), "{after}");
    assert!(!after.contains("descant"), "{after}");
}

/// A pi agent directory's own file, which setup leaves alone.
const PI_SETTINGS: &str = "{\"defaultModel\": \"m\"}\n";

impl World {
    /// Claude Code as in [`World::new`], and pi with `PI_CODING_AGENT_DIR` set, holding a
    /// settings file and no extension.
    fn with_pi() -> Self {
        let mut world = Self::new();
        let pi = world.dir.path().join("pi-agent");
        std::fs::create_dir(&pi).unwrap();
        std::fs::write(pi.join("settings.json"), PI_SETTINGS).unwrap();
        world.pi = Some(pi);
        world
    }

    fn pi_loader_path(&self) -> PathBuf {
        self.pi.as_ref().unwrap().join("extensions/descant.js")
    }

    fn pi_extension_path(&self) -> PathBuf {
        self.home.state.join("pi/descant-pi.js")
    }

    fn assert_pi_set_up(&self) {
        let loader = std::fs::read_to_string(self.pi_loader_path()).unwrap();
        assert!(loader.starts_with("// descant loader\n"), "{loader}");
        assert!(
            loader.contains(&format!("const stateDir = \"{}\";", self.state())),
            "{loader}"
        );
        assert!(
            loader.contains(&format!(
                "const descant = \"{}\";",
                env!("CARGO_BIN_EXE_descant")
            )),
            "{loader}"
        );
        assert_eq!(
            std::fs::read_to_string(self.pi_extension_path()).unwrap(),
            std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../adapters/pi/dist/descant-pi.js")
            )
            .unwrap()
        );
        assert_eq!(
            std::fs::read_to_string(self.pi.as_ref().unwrap().join("settings.json")).unwrap(),
            PI_SETTINGS
        );
    }

    fn assert_pi_removed(&self) {
        assert!(!self.pi_loader_path().exists());
        assert_eq!(
            std::fs::read_to_string(self.pi.as_ref().unwrap().join("settings.json")).unwrap(),
            PI_SETTINGS
        );
    }
}

/// AC-003, AC-008 and AC-012 for pi: listed and changed nothing without `--yes`; set up once,
/// twice changing nothing; removal takes the loader out and says the file is as it was.
#[test]
fn pi_is_listed_set_up_once_and_taken_out() {
    let world = World::with_pi();
    let listed = world.ok(&["setup"]);
    assert!(!world.pi_loader_path().exists());
    assert!(!world.pi_extension_path().exists());
    for said in [
        "pi:".to_owned(),
        format!(
            "{}: adds the loader of Descant's extension",
            world.pi_loader_path().display()
        ),
        format!(
            "{}: Descant's extension, written from this binary",
            world.pi_extension_path().display()
        ),
        format!(
            "backed up first, once, to {}",
            world
                .home
                .state
                .join("setup-backup/pi-descant.js")
                .display()
        ),
        format!(
            "- Setup installs code into pi: the loader {} runs Descant's extension, {}",
            world.pi_loader_path().display(),
            world.pi_extension_path().display()
        ),
    ] {
        assert!(listed.contains(&said), "{said:?} not in:\n{listed}");
    }

    world.ok(&["setup", "--yes"]);
    world.assert_set_up();
    world.assert_pi_set_up();
    let set_up = std::fs::read(world.pi_loader_path()).unwrap();
    let again = world.ok(&["setup", "--yes"]);
    assert_eq!(std::fs::read(world.pi_loader_path()).unwrap(), set_up);
    assert!(
        again.contains(&format!(
            "{}: Descant's loader is there",
            world.pi_loader_path().display()
        )),
        "{again}"
    );

    let listed = world.ok(&["setup", "--remove"]);
    assert!(
        listed.contains(&format!(
            "{}: takes out the loader of Descant's extension",
            world.pi_loader_path().display()
        )),
        "{listed}"
    );
    assert!(world.pi_loader_path().exists());
    let removed = world.ok(&["setup", "--remove", "--yes"]);
    world.assert_removed();
    world.assert_pi_removed();
    assert!(
        removed.contains(&format!(
            "{}: as it was before setup",
            world.pi_loader_path().display()
        )),
        "{removed}"
    );
}

/// Setup and removal stopped at each of pi's steps, and run again, finish the work.
#[test]
fn pi_setup_and_removal_stopped_at_any_point_finish_when_run_again() {
    for step in [
        "setup-pi-extension",
        "setup-backup-pi-loader",
        "setup-pi-loader",
    ] {
        let world = World::with_pi();
        let out = world.run(&["setup", "--yes"], &[("DESCANT_CRASH_AFTER", step)]);
        assert_eq!(out.status.code(), Some(86), "{step}: {}", stderr(&out));
        world.ok(&["setup", "--yes"]);
        world.assert_pi_set_up();
        world.ok(&["setup", "--remove", "--yes"]);
        world.assert_pi_removed();
        world.assert_removed();
    }
    let world = World::with_pi();
    world.ok(&["setup", "--yes"]);
    let out = world.run(
        &["setup", "--remove", "--yes"],
        &[("DESCANT_CRASH_AFTER", "remove-pi-loader")],
    );
    assert_eq!(out.status.code(), Some(86), "{}", stderr(&out));
    world.ok(&["setup", "--remove", "--yes"]);
    world.assert_pi_removed();
    world.assert_removed();
}

/// A `descant.js` that is not Descant's loader, or is one for another state directory, makes
/// setup refuse pi alone, changing nothing for it; removal leaves it.
#[test]
fn a_descant_js_not_of_this_descant_makes_setup_refuse_pi_alone() {
    let other = "// descant loader\nconst stateDir = \"/elsewhere/state\";\n";
    for (text, why) in [
        ("export default () => {};\n", "is not Descant's loader"),
        (other, "is Descant's loader for another state directory"),
    ] {
        let world = World::with_pi();
        std::fs::create_dir_all(world.pi_loader_path().parent().unwrap()).unwrap();
        std::fs::write(world.pi_loader_path(), text).unwrap();
        let out = world.run(&["setup", "--yes"], &[]);
        assert!(!out.status.success());
        assert!(stderr(&out).contains(why), "{}", stderr(&out));
        assert_eq!(
            std::fs::read_to_string(world.pi_loader_path()).unwrap(),
            text
        );
        assert!(!world.pi_extension_path().exists());
        // Claude Code is set up all the same.
        world.assert_set_up();
        world.ok(&["setup", "--remove", "--yes"]);
        assert_eq!(
            std::fs::read_to_string(world.pi_loader_path()).unwrap(),
            text
        );
        world.assert_removed();
    }
}

/// A loader written by someone else while setup runs is refused, and kept.
#[test]
fn a_descant_js_written_while_setup_runs_is_refused() {
    let world = World::with_pi();
    let loader = world.pi_loader_path();
    let out = world.run(
        &["setup", "--yes"],
        &[("DESCANT_AGENT_WRITES", loader.to_str().unwrap())],
    );
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("changed while setup ran"),
        "{}",
        stderr(&out)
    );
    assert_eq!(std::fs::read_to_string(&loader).unwrap(), "\n");
}

#[test]
fn setup_warns_while_pi_runs() {
    let world = World::with_pi();
    let pi = world.home.bin.join("pi");
    std::fs::write(&pi, "#!/bin/sh\nsleep 30\n").unwrap();
    common::chmod(&pi, 0o755);
    let mut running = common::spawn_written(&mut Command::new(&pi));
    std::thread::sleep(Duration::from_millis(200));
    let listed = world.ok(&["setup"]);
    let _ = running.kill();
    let _ = running.wait();
    assert!(
        listed.contains("warning: pi runs (process ") && listed.contains(&running.id().to_string()),
        "{listed}"
    );
}
