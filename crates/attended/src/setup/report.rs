//! What `descant health` says of the Human's own agents (FEAT-003 design, "Sub-agents of attended
//! sessions" and "Setup and removal"): for each agent found, whether its setup is whole, absent
//! or partial, and whether an attended session of it can start sub-agents by the agent's own
//! means. Read from the agents' homes as setup finds them, so it is said with the daemon down.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

use super::codex::{self, CODEX_HOOKS};
use super::pi::{self, Loader};
use super::{CLAUDE_CODE, CLAUDE_CODE_HOOKS, ClaudeCodeHome, CodexHome, Ours, PiHome, Setup};
use super::{entries, read_json};

/// One of the Human's agents in `health`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttendedAgent {
    /// `claude-code`, `codex` or `pi`.
    pub agent: &'static str,
    /// How far its setup goes.
    pub setup: SetupState,
    /// Whether its attended sessions can start sub-agents.
    pub sub_agents: SubAgents,
}

/// How far an agent's setup goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupState {
    /// No entry of this Descant's.
    Absent,
    /// Every entry setup writes.
    Whole,
    /// Some entries and not others: these are missing.
    Partial(Vec<String>),
    /// Its files could not be read.
    Unreadable(String),
    /// Entries of this Descant's not as setup writes them, which setup refuses: these.
    NotAsWritten(Vec<String>),
}

/// Whether an attended session of an agent can start sub-agents by the agent's own means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubAgents {
    /// It can, as the reason says.
    Can(String),
    /// It cannot, as the reason says.
    Cannot(String),
    /// The agent has no sub-agents of its own.
    NoneOfItsOwn,
    /// It could not be found out, as the reason says.
    Unknown(String),
}

/// How long `codex app-server` may take to answer `config/read`.
const CONFIG_READ_WITHIN: Duration = Duration::from_secs(10);

/// What `health` says of each agent found, in the order Claude Code, Codex, pi.
#[must_use]
pub fn report(s: &Setup<'_>) -> Vec<AttendedAgent> {
    let ours = Ours::new(&s.descant, &s.state);
    let mut agents = Vec::new();
    if let Some(home) = s.claude_code.clone().filter(ClaudeCodeHome::found) {
        agents.push(AttendedAgent {
            agent: CLAUDE_CODE,
            setup: claude_setup(&ours, &home).unwrap_or_else(SetupState::Unreadable),
            sub_agents: claude_sub_agents(&home),
        });
    }
    if let Some(home) = s.codex.clone().filter(CodexHome::found) {
        agents.push(AttendedAgent {
            agent: codex::CODEX,
            setup: codex_setup(&ours, &home).unwrap_or_else(SetupState::Unreadable),
            sub_agents: codex_sub_agents(&home),
        });
    }
    if let Some(home) = s.pi.clone().filter(PiHome::found) {
        agents.push(AttendedAgent {
            agent: "pi",
            setup: pi_setup(&ours, &home).unwrap_or_else(SetupState::Unreadable),
            sub_agents: SubAgents::NoneOfItsOwn,
        });
    }
    agents
}

/// Whole, absent or partial, from the entries missing and how many are there.
fn state_of(missing: Vec<String>, present: usize) -> SetupState {
    match (missing.is_empty(), present) {
        (true, _) => SetupState::Whole,
        (false, 0) => SetupState::Absent,
        (false, _) => SetupState::Partial(missing),
    }
}

/// The hook events of `expected` that `found` lacks, each once as many times as it is
/// expected; the waiter named as such.
fn hooks_missing(expected: &[(&str, bool)], found: &[(String, bool)]) -> Vec<String> {
    let mut left: Vec<&(String, bool)> = found.iter().collect();
    let mut missing = Vec::new();
    for (event, wait) in expected {
        match left.iter().position(|(e, w)| e == event && w == wait) {
            Some(at) => {
                left.remove(at);
            }
            None if *wait => missing.push(format!("the {event} hook that waits to wake")),
            None => missing.push(format!("the {event} hook")),
        }
    }
    missing
}

fn claude_setup(ours: &Ours, home: &ClaudeCodeHome) -> Result<SetupState, String> {
    let settings = read_json(&home.settings)?;
    let claude_json = read_json(&home.claude_json)?;
    let found = ours.ours_only(settings.value.as_ref(), claude_json.value.as_ref());
    let unfit: Vec<String> = found
        .hooks
        .iter()
        .filter(|entry| !entry.fits)
        .map(|entry| format!("the {} hook `{}`", entry.event, entry.command))
        .collect();
    if !unfit.is_empty() {
        return Ok(SetupState::NotAsWritten(unfit));
    }
    let hooks: Vec<(String, bool)> = found
        .hooks
        .iter()
        .map(|entry| (entry.event.clone(), entry.wait))
        .collect();
    let mut missing = hooks_missing(&CLAUDE_CODE_HOOKS, &hooks);
    if found.server.is_none() {
        missing.push("the MCP server `descant`".to_owned());
    }
    let present = hooks.len() + usize::from(found.server.is_some());
    Ok(state_of(missing, present))
}

fn codex_setup(ours: &Ours, home: &CodexHome) -> Result<SetupState, String> {
    let hooks = read_json(&home.hooks)?;
    let config = codex::read_toml(&home.config)?;
    let ours_there: Vec<_> = entries(codex::CODEX, hooks.value.as_ref())
        .into_iter()
        .filter(|entry| entry.state == ours.state)
        .collect();
    let unfit: Vec<String> = ours_there
        .iter()
        .filter(|entry| !entry.fits)
        .map(|entry| format!("the {} hook `{}`", entry.event, entry.command))
        .collect();
    if !unfit.is_empty() {
        return Ok(SetupState::NotAsWritten(unfit));
    }
    let found: Vec<(String, bool)> = ours_there
        .into_iter()
        .map(|entry| (entry.event, false))
        .collect();
    let expected: Vec<(&str, bool)> = CODEX_HOOKS.iter().map(|event| (*event, false)).collect();
    let mut missing = hooks_missing(&expected, &found);
    let server = config
        .doc
        .as_ref()
        .and_then(codex::server_of)
        .is_some_and(|server| codex::names_ours(ours, server));
    if !server {
        missing.push("the MCP server `descant`".to_owned());
    }
    Ok(state_of(missing, found.len() + usize::from(server)))
}

fn pi_setup(ours: &Ours, home: &PiHome) -> Result<SetupState, String> {
    let loader = pi::read_loader(&home.loader)?;
    let ours_there = loader
        .as_deref()
        .is_some_and(|bytes| pi::loader_state(bytes) == Loader::Names(ours.state.clone()));
    Ok(if ours_there {
        SetupState::Whole
    } else {
        SetupState::Absent
    })
}

/// Claude Code's sessions can start sub-agents unless its user settings deny both the `Agent`
/// and the `Task` tool.
fn claude_sub_agents(home: &ClaudeCodeHome) -> SubAgents {
    let settings = match read_json(&home.settings) {
        Ok(read) => read.value.unwrap_or_else(|| json!({})),
        Err(e) => return SubAgents::Unknown(e),
    };
    let denied: Vec<&str> = settings
        .pointer("/permissions/deny")
        .and_then(Value::as_array)
        .map(|deny| deny.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let file = home.settings.display();
    if ["Agent", "Task"].iter().all(|tool| denied.contains(tool)) {
        SubAgents::Cannot(format!("{file} denies the `Agent` and `Task` tools"))
    } else {
        SubAgents::Can(format!(
            "{file} does not deny both the `Agent` and `Task` tools; denying both in \
             `permissions.deny` keeps them out"
        ))
    }
}

/// Codex's sessions can start sub-agents unless `config/read` against its home shows both
/// `agents.enabled` and `features.multi_agent_v2` false.
fn codex_sub_agents(home: &CodexHome) -> SubAgents {
    let Some(program) = &home.program else {
        return SubAgents::Unknown("`codex` is not on PATH, to ask its configuration".to_owned());
    };
    let Some(dir) = home.config.parent() else {
        return SubAgents::Unknown("Codex's home has no folder".to_owned());
    };
    match config_read(program, dir) {
        Err(why) => SubAgents::Unknown(why),
        Ok(config) => {
            let off = |section: &str, name: &str| {
                config
                    .get(section)
                    .and_then(|s| s.get(name))
                    .and_then(Value::as_bool)
                    == Some(false)
            };
            if off("agents", "enabled") && off("features", "multi_agent_v2") {
                SubAgents::Cannot(format!(
                    "{} has `agents.enabled` and `features.multi_agent_v2` false",
                    home.config.display()
                ))
            } else {
                SubAgents::Can(format!(
                    "{} does not set both `agents.enabled` and `features.multi_agent_v2` false, \
                     which keeps them out",
                    home.config.display()
                ))
            }
        }
    }
}

/// Codex's effective configuration under the home `dir`, from `config/read` of `program
/// app-server`, which starts no thread and makes no model call. Its plugin sync is turned off,
/// which would otherwise fetch from the network into the home; the app-server is the leader of
/// its own process group, which is ended whole, so nothing it started outlives it.
fn config_read(program: &Path, dir: &Path) -> Result<Value, String> {
    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut child = Command::new(program)
        .args([
            "app-server",
            "--disable",
            "hooks",
            "--disable",
            "plugins",
            "--disable",
            "remote_plugin",
        ])
        .process_group(0)
        .env("CODEX_HOME", dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("running {} app-server: {e}", program.display()))?;
    let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("`codex app-server` gave no pipes".to_owned());
    };
    let (answer, answered) = mpsc::channel();
    std::thread::spawn(move || {
        let mut lines = BufReader::new(output).lines();
        let mut send = |message: Value| writeln!(input, "{message}").and_then(|()| input.flush());
        let mut ask = || -> Result<Value, String> {
            let failed = |e: std::io::Error| format!("talking to `codex app-server`: {e}");
            let mut reply = |id: u64| -> Result<Value, String> {
                for line in lines.by_ref() {
                    let message: Value = serde_json::from_str(&line.map_err(failed)?)
                        .map_err(|e| format!("`codex app-server` wrote what is not JSON: {e}"))?;
                    if message.get("id").and_then(Value::as_u64) == Some(id) {
                        return match message.get("result") {
                            Some(result) => Ok(result.clone()),
                            None => Err(format!("`codex app-server` refused: {message}")),
                        };
                    }
                }
                Err("`codex app-server` ended without answering".to_owned())
            };
            send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"clientInfo": {"name": "descant", "version": env!("CARGO_PKG_VERSION")}}}))
            .map_err(failed)?;
            reply(1)?;
            send(json!({"jsonrpc": "2.0", "method": "initialized"})).map_err(failed)?;
            send(
                json!({"jsonrpc": "2.0", "id": 2, "method": "config/read", "params": {"cwd": cwd}}),
            )
            .map_err(failed)?;
            let result = reply(2)?;
            result
                .get("config")
                .filter(|config| config.is_object())
                .cloned()
                .ok_or_else(|| "`config/read` gave no configuration".to_owned())
        };
        let _ = answer.send(ask());
    });
    let read = answered
        .recv_timeout(CONFIG_READ_WITHIN)
        .unwrap_or_else(|_| {
            Err("`codex app-server` did not answer `config/read` within 10 s".to_owned())
        });
    end_group(&mut child);
    read
}

/// Ends the process group `child` leads, whatever of it still runs, and reaps `child`.
fn end_group(child: &mut Child) {
    if let Some(pid) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_hooks_are_named_once_each() {
        let found = vec![
            ("Stop".to_owned(), false),
            ("SessionStart".to_owned(), false),
        ];
        assert_eq!(
            hooks_missing(&CLAUDE_CODE_HOOKS, &found),
            [
                "the UserPromptSubmit hook",
                "the Stop hook that waits to wake",
                "the SessionEnd hook"
            ]
        );
        assert_eq!(state_of(Vec::new(), 6), SetupState::Whole);
        assert_eq!(state_of(vec!["x".to_owned()], 0), SetupState::Absent);
    }
}
