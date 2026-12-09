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
        Self { home, dir, config }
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
            .env("PATH", self.home.path())
            .env("HOME", self.user_home())
            .env_remove("DESCANT_CRASH_AFTER")
            .env_remove("DESCANT_AGENT_WRITES")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match &self.config {
            Some(config) => command.env("CLAUDE_CONFIG_DIR", config),
            None => command.env_remove("CLAUDE_CONFIG_DIR"),
        };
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
/// creates them when they are absent; removal leaves nothing behind but Claude Code's own writes.
#[test]
fn without_a_configuration_directory_setup_uses_the_home() {
    let world = World::bare(false);
    std::fs::create_dir(world.user_home().join(".claude")).unwrap();
    world.ok(&["setup", "--yes"]);
    world.assert_set_up();
    let removed = world.ok(&["setup", "--remove", "--yes"]);
    assert_eq!(world.settings(), json!({}));
    assert_eq!(
        world.claude_json(),
        json!({"numStartups": 2, "mcpServers": {}})
    );
    assert!(
        removed.contains("differs from its backup in the whole file"),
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
