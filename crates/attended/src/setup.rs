//! `descant setup` and its removal (FEAT-003 design, "Setup and removal"), for Claude Code and
//! Codex.
//!
//! Setup lists what it would change and the statements AC-008 requires, and changes nothing;
//! with `--yes` it writes the registration key, backs each file up once, and adds Descant's
//! entries: for Claude Code, hook entries in its user `settings.json` and the MCP server
//! `descant` through `claude mcp add --scope user`, Claude Code's own writer of
//! `~/.claude.json`; for Codex, hook entries in `hooks.json` and `[mcp_servers.descant]` in
//! `config.toml` ([`codex`]). Every entry names this state directory, which makes it Descant's.
//! An agent whose files hold an entry not of this form is refused, and the others set up. Removal takes out exactly those
//! entries and the key, then lists what differs from the backups: the agent's own rewrites.
//!
//! Each change is idempotent, so setup or removal stopped at any point and run again finishes
//! the work; the backups, each written before its file's first change, are the list of files
//! setup changed. Setup and removal hold `setup.lock` for their whole run.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use descant_protocol::StateDir;
use serde_json::{Value, json};

/// Claude Code's events that run Descant's hooks, and whether the entry is the waiter.
const CLAUDE_CODE_HOOKS: [(&str, bool); 5] = [
    ("SessionStart", false),
    ("UserPromptSubmit", false),
    ("Stop", false),
    ("Stop", true),
    ("SessionEnd", false),
];

/// Claude Code's name in a hook command, and its file of hooks in an error.
const CLAUDE_CODE: &str = "claude-code";
const CLAUDE_SETTINGS: &str = "Claude Code's settings.json";

/// The waiter's `timeout`, in seconds: two hours (FEAT-003 design, "Waking").
const WAITER_TIMEOUT_SECS: u64 = 7200;

/// Writes a line of what setup does, formatted as `format!` does.
macro_rules! say {
    ($s:expr, $($arg:tt)*) => {
        say($s, &format!($($arg)*))
    };
}

mod codex;
mod pi;
mod report;

pub use codex::CodexHome;
use codex::{CodexPlan, CodexRemoval};
pub use pi::PiHome;
use pi::{PiPlan, PiRemoval};
pub use report::{AttendedAgent, SetupState, SubAgents, report};

/// Where Claude Code keeps what setup changes, as its own variables place it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeCodeHome {
    /// Its user `settings.json`: `$CLAUDE_CONFIG_DIR/settings.json`, else
    /// `~/.claude/settings.json`.
    pub settings: PathBuf,
    /// The file `claude mcp add --scope user` writes: `$CLAUDE_CONFIG_DIR/.claude.json`, else
    /// `~/.claude.json`.
    pub claude_json: PathBuf,
    /// The `claude` program `PATH` finds, if any.
    pub program: Option<PathBuf>,
}

impl ClaudeCodeHome {
    /// Claude Code's home given `CLAUDE_CONFIG_DIR`, `HOME` and `PATH`; `None` without a home.
    #[must_use]
    pub fn from(
        config_dir: Option<PathBuf>,
        home: Option<PathBuf>,
        path: Option<&std::ffi::OsStr>,
    ) -> Option<Self> {
        let program = path.and_then(|path| {
            std::env::split_paths(path)
                .map(|dir| dir.join("claude"))
                .find(|candidate| candidate.is_file())
        });
        let (settings, claude_json) = match (config_dir, home) {
            (Some(dir), _) => (dir.join("settings.json"), dir.join(".claude.json")),
            (None, Some(home)) => (
                home.join(".claude").join("settings.json"),
                home.join(".claude.json"),
            ),
            (None, None) => return None,
        };
        Some(Self {
            settings,
            claude_json,
            program,
        })
    }

    /// Whether Claude Code is there to set up: on `PATH`, or its home present.
    fn found(&self) -> bool {
        self.program.is_some()
            || self.settings.parent().is_some_and(Path::exists)
            || self.claude_json.exists()
    }
}

/// What setup and removal work with.
pub struct Setup<'a> {
    /// The `descant` binary the entries run, by absolute path.
    pub descant: PathBuf,
    /// The state directory the entries name.
    pub state: StateDir,
    /// Claude Code's home, if it has one.
    pub claude_code: Option<ClaudeCodeHome>,
    /// The pids of the Human's `claude` processes.
    pub claude_running: Vec<u32>,
    /// Codex's home, if it has one.
    pub codex: Option<CodexHome>,
    /// The pids of the Human's `codex` processes.
    pub codex_running: Vec<u32>,
    /// pi's agent directory, if it has one.
    pub pi: Option<PiHome>,
    /// The pids of the Human's `pi` processes.
    pub pi_running: Vec<u32>,
    /// Where setup says what it does.
    pub out: &'a mut dyn Write,
}

impl std::fmt::Debug for Setup<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Setup")
            .field("descant", &self.descant)
            .field("state", &self.state)
            .field("claude_code", &self.claude_code)
            .field("codex", &self.codex)
            .field("pi", &self.pi)
            .finish_non_exhaustive()
    }
}

/// How a run goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    /// Make the changes; otherwise only list them.
    pub yes: bool,
    /// Refuse, rather than wait, when another setup or removal runs.
    pub no_wait: bool,
}

/// Lists what setup would change, with the statements AC-008 requires; with `run.yes`, makes
/// the changes.
///
/// # Errors
///
/// What stopped it, in words: an agent's file it refuses, a lock held with `--no-wait`, or a
/// failed write.
pub fn setup(s: &mut Setup<'_>, run: Run) -> Result<(), String> {
    under_lock(s, run, setup_locked)
}

fn setup_locked(s: &mut Setup<'_>, run: Run) -> Result<(), String> {
    let claude = s.claude_code.clone().filter(ClaudeCodeHome::found);
    let codex = s.codex.clone().filter(CodexHome::found);
    let pi = s.pi.clone().filter(PiHome::found);
    if claude.is_none() && codex.is_none() && pi.is_none() {
        say!(
            s,
            "No agent to set up: none of Claude Code, Codex and pi is on PATH or has a home."
        )?;
        return statements(s, None, None, None);
    }
    let ours = Ours::new(&s.descant, &s.state);
    let mut refused = Vec::new();
    let claude = claude.and_then(|home| {
        ClaudePlan::new(&ours, home)
            .map_err(|e| refused.push(e))
            .ok()
    });
    let codex = codex.and_then(|home| {
        CodexPlan::new(&ours, home)
            .map_err(|e| refused.push(e))
            .ok()
    });
    let pi = pi.and_then(|home| {
        PiPlan::new(&ours, &s.state, home)
            .map_err(|e| refused.push(e))
            .ok()
    });
    let any = claude.is_some() || codex.is_some() || pi.is_some();
    if let Some(plan) = &claude {
        plan.list(s, &ours)?;
    }
    if let Some(plan) = &codex {
        plan.list(s, &ours)?;
    }
    if let Some(plan) = &pi {
        plan.list(s)?;
    }
    if any && !s.state.attended_key().exists() {
        say!(
            s,
            "  {}: the registration key, written (0600)",
            s.state.attended_key().display()
        )?;
    }
    running_warning(s, claude.is_some(), codex.is_some(), pi.is_some())?;
    statements(
        s,
        claude.as_ref().map(|plan| &plan.home),
        codex.as_ref().map(|plan| &plan.home),
        pi.as_ref().map(|plan| &plan.home),
    )?;
    if !run.yes {
        listing_read();
        say!(
            s,
            "Nothing was changed; `descant setup --yes` makes these changes."
        )?;
        return refusals(&refused);
    }
    if !any {
        return refusals(&refused);
    }

    s.state
        .create_private()
        .map_err(|e| format!("refusing to set up: {e}"))?;
    write_key(&s.state)?;
    if let Some(plan) = &claude {
        plan.apply(s, &ours)?;
        say!(
            s,
            "Set up. Claude Code sessions started from now on run Descant's entries."
        )?;
    }
    if let Some(plan) = &codex {
        plan.apply(s)?;
        say!(
            s,
            "Set up. Codex sessions started from now on with `--dangerously-bypass-hook-trust` \
             run Descant's hooks; every Codex session has its tools."
        )?;
    }
    if let Some(plan) = &pi {
        plan.apply(s)?;
        say!(
            s,
            "Set up. pi sessions started from now on run Descant's extension."
        )?;
    }
    refusals(&refused)
}

/// `Err` naming every agent setup refused, so the run fails after doing the others.
fn refusals(refused: &[String]) -> Result<(), String> {
    if refused.is_empty() {
        Ok(())
    } else {
        Err(refused.join("\n"))
    }
}

/// What setup will do for Claude Code.
struct ClaudePlan {
    home: ClaudeCodeHome,
    settings: Read,
    missing: Vec<(&'static str, bool)>,
    server_missing: bool,
}

impl ClaudePlan {
    /// What setup adds to `home`, or why it refuses Claude Code.
    fn new(ours: &Ours, home: ClaudeCodeHome) -> Result<Self, String> {
        let settings = read_json(&home.settings)?;
        let claude_json = read_json(&home.claude_json)?;
        let found = ours.found(settings.value.as_ref(), claude_json.value.as_ref())?;
        let missing: Vec<(&str, bool)> = CLAUDE_CODE_HOOKS
            .into_iter()
            .filter(|(event, wait)| {
                !found
                    .hooks
                    .iter()
                    .any(|entry| entry.event == *event && entry.wait == *wait)
            })
            .collect();
        let server_missing = found.server.is_none();
        if server_missing && home.program.is_none() {
            return Err(
                "Claude Code: `claude` is not on PATH, and its MCP server is added only through \
                 `claude mcp add`; setup changes nothing for it"
                    .to_owned(),
            );
        }
        Ok(Self {
            home,
            settings,
            missing,
            server_missing,
        })
    }

    fn list(&self, s: &mut Setup<'_>, ours: &Ours) -> Result<(), String> {
        list_setup(s, &self.home, ours, &self.missing, self.server_missing)
    }

    fn apply(&self, s: &Setup<'_>, ours: &Ours) -> Result<(), String> {
        let home = &self.home;
        // Each file is backed up before setup's first change to it, and also when it holds
        // entries of Descant's already, which removal will take out.
        backup_once(&s.state, &home.settings, SETTINGS_BACKUP)?;
        crash_point("setup-backup-settings");
        if !self.missing.is_empty() {
            let mut value = self.settings.value.clone().unwrap_or_else(|| json!({}));
            for (event, wait) in &self.missing {
                add_hook(
                    &mut value,
                    CLAUDE_SETTINGS,
                    event,
                    &ours.hook_command(CLAUDE_CODE, event, *wait),
                    *wait,
                )?;
            }
            write_checked(&home.settings, self.settings.bytes.as_deref(), &value)?;
            crash_point("setup-settings");
        }
        backup_once(&s.state, &home.claude_json, CLAUDE_JSON_BACKUP)?;
        crash_point("setup-backup-claude-json");
        if self.server_missing {
            let program = home
                .program
                .as_deref()
                .ok_or("Claude Code: `claude` is not on PATH")?;
            let mut args: Vec<String> = ["mcp", "add", "--scope", "user", "descant", "--"]
                .map(str::to_owned)
                .to_vec();
            args.push(s.descant.display().to_string());
            args.extend(ours.server_args());
            server_still(&home.claude_json, None)?;
            claude(program, &args)?;
            crash_point("setup-server");
        }
        Ok(())
    }
}

/// Lists Descant's entries naming this state directory; with `run.yes`, takes them out, and
/// the key, then lists every key that differs from the backups.
///
/// # Errors
///
/// What stopped it, in words.
pub fn remove(s: &mut Setup<'_>, run: Run) -> Result<(), String> {
    under_lock(s, run, remove_locked)
}

fn remove_locked(s: &mut Setup<'_>, run: Run) -> Result<(), String> {
    let ours = Ours::new(&s.descant, &s.state);
    let home = s.claude_code.clone();
    let (settings, found) = match &home {
        Some(home) => {
            let settings = read_json(&home.settings)?;
            let claude_json = read_json(&home.claude_json)?;
            let found = ours.ours_only(settings.value.as_ref(), claude_json.value.as_ref());
            (Some(settings), found)
        }
        None => (None, Found::default()),
    };
    let codex = s
        .codex
        .clone()
        .filter(CodexHome::found)
        .map(|home| CodexRemoval::new(&ours, home))
        .transpose()?;
    let pi =
        s.pi.clone()
            .filter(PiHome::found)
            .map(|home| PiRemoval::new(&ours, home))
            .transpose()?;
    let key = s.state.attended_key();
    list_removal(s, home.as_ref(), &found)?;
    if let Some(codex) = &codex {
        codex.list(s)?;
    }
    if let Some(pi) = &pi {
        pi.list(s)?;
    }
    if key.exists() {
        say!(s, "  {}: the registration key, removed", key.display())?;
    }
    running_warning(s, home.is_some(), codex.is_some(), pi.is_some())?;
    if !run.yes {
        listing_read();
        return say!(
            s,
            "Nothing was changed; `descant setup --remove --yes` takes these out."
        );
    }

    if let (Some(home), Some(settings)) = (&home, &settings) {
        remove_claude_code(s, &ours, home, settings, &found)?;
    }
    if let Some(codex) = &codex {
        codex.apply(s, &ours)?;
    }
    if let Some(pi) = &pi {
        pi.apply()?;
    }
    match fs::remove_file(&key) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("removing {}: {e}", key.display())),
    }
    crash_point("remove-key");
    if let Some(home) = &home {
        differences(s, &home.settings, SETTINGS_BACKUP, Format::Json)?;
        differences(s, &home.claude_json, CLAUDE_JSON_BACKUP, Format::Json)?;
    }
    if let Some(codex) = &codex {
        differences(s, &codex.home.hooks, codex::HOOKS_BACKUP, Format::Json)?;
        differences(s, &codex.home.config, codex::CONFIG_BACKUP, Format::Toml)?;
    }
    if let Some(pi) = &pi {
        pi.differences(s)?;
    }
    // Nothing setup changed is left: the backups go too.
    match fs::remove_dir_all(s.state.setup_backup()) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!(
                "removing {}: {e}",
                s.state.setup_backup().display()
            ));
        }
    }
    say!(s, "Removed.")
}

/// Takes Descant's entries `found` out of Claude Code's files.
fn remove_claude_code(
    s: &Setup<'_>,
    ours: &Ours,
    home: &ClaudeCodeHome,
    settings: &Read,
    found: &Found,
) -> Result<(), String> {
    if !found.hooks.is_empty() {
        let backup = Backup::read(&s.state, SETTINGS_BACKUP)?;
        let mut value = settings.value.clone().unwrap_or_else(|| json!({}));
        take_out_hooks(CLAUDE_CODE, &mut value, ours, backup.value().as_ref());
        // Nothing else changed since the backup: the file is put back as it was, byte for
        // byte, or taken away if it was absent.
        let read = settings.bytes.as_deref();
        match &backup {
            Backup::Absent if value == json!({}) => remove_checked(&home.settings, read)?,
            Backup::Bytes(bytes) if backup.value().as_ref() == Some(&value) => {
                write_bytes_checked(&home.settings, read, bytes)?;
            }
            _ => write_checked(&home.settings, read, &value)?,
        }
        crash_point("remove-settings");
    }
    if found.server.is_some() {
        let Some(program) = &home.program else {
            return Err("Claude Code: `claude` is not on PATH, and its MCP server is taken out only through `claude mcp remove`".to_owned());
        };
        let args = ["mcp", "remove", "--scope", "user", "descant"].map(str::to_owned);
        server_still(&home.claude_json, found.server.as_ref())?;
        claude(program, &args)?;
        crash_point("remove-server");
    }
    Ok(())
}

/// Runs `step` holding `setup.lock`. A listing with no lock file to hold, as before any setup,
/// is written once it is whole, and made again under the lock if a first setup began meanwhile:
/// it never shows a setup half done.
fn under_lock(
    s: &mut Setup<'_>,
    run: Run,
    step: fn(&mut Setup<'_>, Run) -> Result<(), String>,
) -> Result<(), String> {
    if let Some(_lock) = lock(&s.state, run)? {
        return step(s, run);
    }
    let mut listing = Vec::new();
    let listed = step(
        &mut Setup {
            descant: s.descant.clone(),
            state: s.state.clone(),
            claude_code: s.claude_code.clone(),
            claude_running: s.claude_running.clone(),
            codex: s.codex.clone(),
            codex_running: s.codex_running.clone(),
            pi: s.pi.clone(),
            pi_running: s.pi_running.clone(),
            out: &mut listing,
        },
        run,
    );
    if s.state.setup_lock().exists() {
        return under_lock(s, run, step);
    }
    s.out.write_all(&listing).map_err(|e| e.to_string())?;
    listed
}

/// Says what setup adds, and what is there already.
fn list_setup(
    s: &mut Setup<'_>,
    home: &ClaudeCodeHome,
    ours: &Ours,
    missing: &[(&str, bool)],
    server_missing: bool,
) -> Result<(), String> {
    say!(s, "Claude Code:")?;
    if missing.is_empty() {
        say!(
            s,
            "  {}: Descant's hook entries are there",
            home.settings.display()
        )?;
    } else {
        say!(s, "  {}: adds the hook entries", home.settings.display())?;
        for (event, wait) in missing {
            say!(
                s,
                "    {event}: {}",
                ours.hook_command("claude-code", event, *wait)
            )?;
        }
    }
    backup_listed(s, SETTINGS_BACKUP)?;
    if server_missing {
        say!(
            s,
            "  {}: adds the MCP server `descant` through `claude mcp add --scope user`: {}",
            home.claude_json.display(),
            ours.server_command()
        )?;
    } else {
        say!(
            s,
            "  {}: the MCP server `descant` is there",
            home.claude_json.display()
        )?;
    }
    backup_listed(s, CLAUDE_JSON_BACKUP)
}

/// Says the backup setup makes of a file, unless it is made already.
fn backup_listed(s: &mut Setup<'_>, name: &str) -> Result<(), String> {
    if matches!(Backup::read(&s.state, name)?, Backup::None) {
        say!(
            s,
            "    backed up first, once, to {}",
            backup_of(&s.state, name).display()
        )?;
    }
    Ok(())
}

/// Says what removal takes out.
fn list_removal(
    s: &mut Setup<'_>,
    home: Option<&ClaudeCodeHome>,
    found: &Found,
) -> Result<(), String> {
    if let Some(home) = home {
        say!(s, "Claude Code:")?;
        if found.hooks.is_empty() {
            say!(
                s,
                "  {}: no hook entry of Descant's",
                home.settings.display()
            )?;
        } else {
            say!(
                s,
                "  {}: takes out the hook entries",
                home.settings.display()
            )?;
            for entry in &found.hooks {
                say!(s, "    {}: {}", entry.event, entry.command)?;
            }
        }
        if let Some(server) = &found.server {
            say!(
                s,
                "  {}: takes out the MCP server `descant` through `claude mcp remove --scope user descant`: {server}",
                home.claude_json.display()
            )?;
        } else {
            say!(
                s,
                "  {}: no MCP server of Descant's",
                home.claude_json.display()
            )?;
        }
    }
    Ok(())
}

/// Descant's entries for this binary and state directory.
struct Ours {
    descant: String,
    state: String,
}

/// Descant's entries naming this state directory that an agent's files hold, as they are.
#[derive(Debug, Default)]
struct Found {
    hooks: Vec<Entry>,
    server: Option<Value>,
}

impl Ours {
    fn new(descant: &Path, state: &StateDir) -> Self {
        Self {
            descant: descant.display().to_string(),
            state: state.root().display().to_string(),
        }
    }

    fn hook_command(&self, agent: &str, event: &str, wait: bool) -> String {
        let wait = if wait { " --wait" } else { "" };
        format!(
            "{} hook {agent} {event}{wait} --state-dir {}",
            quote(&self.descant),
            quote(&self.state)
        )
    }

    fn server_args(&self) -> Vec<String> {
        ["mcp", "--attended", "--state-dir", &self.state]
            .map(str::to_owned)
            .to_vec()
    }

    fn server_command(&self) -> String {
        let mut words = vec![quote(&self.descant)];
        words.extend(self.server_args().iter().map(|a| quote(a)));
        words.join(" ")
    }

    /// Descant's entries in `settings` and `claude_json`, refusing any of Descant's naming
    /// another state directory or not of its form, and a `descant` server not of Descant's form.
    fn found(
        &self,
        settings: Option<&Value>,
        claude_json: Option<&Value>,
    ) -> Result<Found, String> {
        let mut found = Found::default();
        for entry in entries(CLAUDE_CODE, settings) {
            let Entry {
                event,
                command,
                state,
                fits,
                ..
            } = &entry;
            if *state != self.state {
                return Err(format!(
                    "Claude Code: the {event} hook `{command}` is Descant's for another state \
                     directory; setup changes nothing for Claude Code"
                ));
            }
            if !fits {
                return Err(format!(
                    "Claude Code: the {event} hook `{command}` is not as setup writes it (the \
                     waiter is asynchronous with `asyncRewake`, the others are not); setup \
                     changes nothing for Claude Code"
                ));
            }
            found.hooks.push(entry);
        }
        if let Some(server) = claude_json.and_then(|v| v.get("mcpServers")?.get("descant")) {
            if !self.is_our_server(server) {
                return Err(format!(
                    "Claude Code: an MCP server `descant` is there and is not this Descant's \
                     ({server}); setup changes nothing for Claude Code"
                ));
            }
            found.server = Some(server.clone());
        }
        Ok(found)
    }

    /// Descant's entries naming this state directory, whatever else is there.
    fn ours_only(&self, settings: Option<&Value>, claude_json: Option<&Value>) -> Found {
        Found {
            hooks: entries(CLAUDE_CODE, settings)
                .into_iter()
                .filter(|entry| entry.state == self.state)
                .collect(),
            server: claude_json
                .and_then(|v| v.get("mcpServers")?.get("descant"))
                .filter(|server| self.is_our_server(server))
                .cloned(),
        }
    }

    fn is_our_server(&self, server: &Value) -> bool {
        let command = server.get("command").and_then(Value::as_str);
        let args: Option<Vec<&str>> = server
            .get("args")
            .and_then(Value::as_array)
            .and_then(|args| args.iter().map(Value::as_str).collect());
        command.is_some_and(is_descant)
            && args.is_some_and(|args| {
                args == ["mcp", "--attended", "--state-dir", self.state.as_str()]
            })
    }
}

/// A hook entry of Descant's in Claude Code's settings: under its event, the command
/// `<descant> hook claude-code <event> [--wait] --state-dir <path>`.
#[derive(Debug)]
struct Entry {
    event: String,
    command: String,
    wait: bool,
    state: String,
    /// Whether its other keys are as setup writes them: the waiter asynchronous with
    /// `asyncRewake`, the others synchronous.
    fits: bool,
}

/// The entry `hook`, under `event`, is, if it is one of Descant's for `agent`.
fn entry(agent: &str, event: &str, hook: &Value) -> Option<Entry> {
    let command = hook.get("command").and_then(Value::as_str)?;
    let words = words(command)?;
    let [program, word, named_agent, named, rest @ ..] = words.as_slice() else {
        return None;
    };
    if !is_descant(program) || word != "hook" || named_agent != agent || named != event {
        return None;
    }
    let (wait, rest) = match rest {
        [flag, rest @ ..] if flag == "--wait" => (true, rest),
        rest => (false, rest),
    };
    let [flag, state] = rest else {
        return None;
    };
    if flag != "--state-dir" {
        return None;
    }
    // A hook of Descant's runs a command; any other type is not one, whatever it names.
    if hook.get("type").and_then(Value::as_str) != Some("command") {
        return None;
    }
    let on = |key: &str| hook.get(key).and_then(Value::as_bool).unwrap_or(false);
    let only_setups = hook
        .as_object()
        .is_some_and(|keys| keys.keys().all(|key| key == "type" || key == "command"));
    let fits = if agent != CLAUDE_CODE {
        // Codex's: as setup writes it, the type and the command alone.
        !wait && only_setups
    } else if wait {
        agent == CLAUDE_CODE && event == "Stop" && on("async") && on("asyncRewake")
    } else {
        !on("async") && !on("asyncRewake")
    };
    Some(Entry {
        event: event.to_owned(),
        command: command.to_owned(),
        wait,
        state: state.clone(),
        fits,
    })
}

fn is_descant(program: &str) -> bool {
    Path::new(program)
        .file_name()
        .is_some_and(|name| name == "descant")
}

/// Every entry of Descant's for `agent` in `settings`, the agent's file of hooks.
fn entries(agent: &str, settings: Option<&Value>) -> Vec<Entry> {
    let mut found = Vec::new();
    let Some(hooks) = settings
        .and_then(|s| s.get("hooks"))
        .and_then(Value::as_object)
    else {
        return found;
    };
    for (event, groups) in hooks {
        for group in groups.as_array().into_iter().flatten() {
            for hook in group
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                found.extend(entry(agent, event, hook));
            }
        }
    }
    found
}

/// Adds a group running `command` for `event` to `settings`, the file `file` names; the waiter's
/// is asynchronous and wakes the session when it exits 2.
fn add_hook(
    settings: &mut Value,
    file: &str,
    event: &str,
    command: &str,
    wait: bool,
) -> Result<(), String> {
    let mut hook = json!({"type": "command", "command": command});
    if wait {
        hook["async"] = json!(true);
        hook["asyncRewake"] = json!(true);
        hook["timeout"] = json!(WAITER_TIMEOUT_SECS);
    }
    let root = settings
        .as_object_mut()
        .ok_or_else(|| format!("{file} is not a JSON object"))?;
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| format!("{file} has `hooks` that is not an object"))?;
    hooks
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| format!("{file} has hooks for {event} that are not a list"))?
        .push(json!({"hooks": [hook]}));
    Ok(())
}

/// Takes every hook of Descant's naming this state directory out of `settings`, with each
/// group of setup's form this leaves empty, and each event's list and the `hooks` object this
/// leaves empty unless `backup`, the file before setup, holds it.
fn take_out_hooks(agent: &str, settings: &mut Value, ours: &Ours, backup: Option<&Value>) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return;
    };
    let in_backup = |path: &[&str]| {
        backup
            .and_then(|backup| path.iter().try_fold(backup, |value, key| value.get(key)))
            .is_some()
    };
    let mut emptied = Vec::new();
    for (event, groups) in hooks.iter_mut() {
        let Some(groups) = groups.as_array_mut() else {
            continue;
        };
        let before = groups.len();
        groups.retain_mut(|group| {
            // A group setup wrote holds only its list; one with more, such as a `matcher`,
            // is the Human's and stays.
            let setups = group.as_object().is_some_and(|group| group.len() == 1);
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let had = list.len();
            // Codex's entries only as setup writes them: one with more is the Human's.
            list.retain(|hook| {
                entry(agent, event, hook)
                    .is_none_or(|e| e.state != ours.state || (agent != CLAUDE_CODE && !e.fits))
            });
            had == list.len() || !list.is_empty() || !setups
        });
        if groups.is_empty() && before > 0 && !in_backup(&["hooks", event]) {
            emptied.push(event.clone());
        }
    }
    let had_events = !hooks.is_empty();
    for event in emptied {
        hooks.remove(&event);
    }
    if had_events && hooks.is_empty() && !in_backup(&["hooks"]) {
        root.remove("hooks");
    }
}

/// Splits a command line as a POSIX shell does for words, quotes and backslashes; `None` for
/// anything else (a variable, an unclosed quote).
fn words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => word.push(chars.next()?),
                        '$' | '`' => return None,
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                word.push(chars.next()?);
            }
            '$' | '`' | ';' | '&' | '|' | '<' | '>' | '(' | ')' | '*' | '?' => return None,
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

/// `word`, quoted for a POSIX shell when it needs to be.
fn quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:@%=,".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// A file as setup read it: its bytes, and their JSON, `None` when it is absent.
struct Read {
    bytes: Option<Vec<u8>>,
    value: Option<Value>,
}

fn read_json(path: &Path) -> Result<Read, String> {
    match fs::read(path) {
        Ok(bytes) => {
            let value = if bytes.iter().all(u8::is_ascii_whitespace) {
                json!({})
            } else {
                serde_json::from_slice(&bytes)
                    .map_err(|e| format!("{} is not JSON setup can read: {e}", path.display()))?
            };
            Ok(Read {
                bytes: Some(bytes),
                value: Some(value),
            })
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Read {
            bytes: None,
            value: None,
        }),
        Err(e) => Err(format!("reading {}: {e}", path.display())),
    }
}

/// Writes `value` to `path` through a new file renamed into place, unless `path` changed since
/// setup read it as `read`: then the file is refused.
fn write_checked(path: &Path, read: Option<&[u8]>, value: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    text.push('\n');
    write_bytes_checked(path, read, text.as_bytes())
}

fn write_bytes_checked(path: &Path, read: Option<&[u8]>, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    }
    let mode = fs::metadata(path).map_or(0o600, |meta| meta.permissions().mode() & 0o7777);
    let tmp = path.with_file_name(format!(
        ".{}.descant-setup",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    let written = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(mode)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))
    })();
    written.map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    crash_point("before-rename");
    agent_writes(path);
    // The agent may have written the file since setup read it: then it is not replaced.
    let now = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("reading {}: {e}", path.display())),
    };
    if now.as_deref() != read {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "{} changed while setup ran (the agent may have written it); nothing was written to \
             it: run setup again",
            path.display()
        ));
    }
    fs::rename(&tmp, path).map_err(|e| format!("replacing {}: {e}", path.display()))
}

/// The backups' names of Claude Code's `settings.json` and `.claude.json`.
const SETTINGS_BACKUP: &str = "claude-code-settings.json";
const CLAUDE_JSON_BACKUP: &str = "claude-code-claude.json";

/// What setup's backup of a file holds.
enum Backup {
    /// There is no backup: setup never got to that file.
    None,
    /// The file was absent.
    Absent,
    /// The file's bytes.
    Bytes(Vec<u8>),
}

impl Backup {
    fn read(state: &StateDir, name: &str) -> Result<Self, String> {
        let dir = state.setup_backup();
        if dir.join(format!("{name}.absent")).exists() {
            return Ok(Self::Absent);
        }
        match fs::read(dir.join(name)) {
            Ok(bytes) => Ok(Self::Bytes(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::None),
            Err(e) => Err(format!("reading the backup of {name}: {e}")),
        }
    }

    /// The JSON the file held, `{}` for an empty one; `None` when it was absent, unreadable, or
    /// there is no backup.
    fn value(&self) -> Option<Value> {
        match self {
            Self::Bytes(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => Some(json!({})),
            Self::Bytes(bytes) => serde_json::from_slice(bytes).ok(),
            Self::None | Self::Absent => None,
        }
    }
}

/// Removes `path`, unless it changed since setup read it as `read`.
fn remove_checked(path: &Path, read: Option<&[u8]>) -> Result<(), String> {
    agent_writes(path);
    let now = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("reading {}: {e}", path.display())),
    };
    if now.as_deref() != read {
        return Err(format!(
            "{} changed while removal ran (the agent may have written it); it was not removed: \
             run removal again",
            path.display()
        ));
    }
    fs::remove_file(path).map_err(|e| format!("removing {}: {e}", path.display()))
}

/// The backup of an agent's file, by name.
fn backup_of(state: &StateDir, name: &str) -> PathBuf {
    state.setup_backup().join(name)
}

/// Copies `path` to the backups the first time only, written, synced and renamed into place;
/// a file that is absent is backed up as `<name>.absent`.
fn backup_once(state: &StateDir, path: &Path, name: &str) -> Result<(), String> {
    let dir = state.setup_backup();
    let backup = dir.join(name);
    let absent = dir.join(format!("{name}.absent"));
    if backup.exists() || absent.exists() {
        return Ok(());
    }
    let made = (|| -> io::Result<()> {
        fs::create_dir_all(&dir)?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        let (target, bytes) = match fs::read(path) {
            Ok(bytes) => (backup, bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (absent, Vec::new()),
            Err(e) => return Err(e),
        };
        let tmp = dir.join(format!(".{name}.tmp"));
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, &target)?;
        File::open(&dir)?.sync_all()
    })();
    made.map_err(|e| format!("backing up {}: {e}", path.display()))
}

/// How an agent's file is written.
#[derive(Debug, Clone, Copy)]
enum Format {
    Json,
    Toml,
}

impl Format {
    /// The file's keys and values as JSON; `None` when it is not of this format.
    fn parse(self, bytes: &[u8]) -> Option<Value> {
        match self {
            Self::Json if bytes.iter().all(u8::is_ascii_whitespace) => Some(json!({})),
            Self::Json => serde_json::from_slice(bytes).ok(),
            Self::Toml => codex::toml_bytes_json(bytes),
        }
    }
}

/// Lists the keys in which `file`, of `format`, differs from its backup: what the agent rewrote
/// itself.
fn differences(s: &mut Setup<'_>, file: &Path, name: &str, format: Format) -> Result<(), String> {
    let before = match Backup::read(&s.state, name)? {
        // Never changed by setup: nothing to compare.
        Backup::None => return Ok(()),
        // An absent file compares as one with no keys, so what came since is named key by key.
        Backup::Absent => json!({}),
        Backup::Bytes(bytes) => format.parse(&bytes).unwrap_or(Value::Null),
    };
    let after = match fs::read(file) {
        Ok(bytes) => format.parse(&bytes).unwrap_or(Value::Null),
        Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(format!("reading {}: {e}", file.display())),
    };
    let mut keys = Vec::new();
    diff("", Some(&before), Some(&after), &mut keys);
    if keys.is_empty() {
        say!(s, "  {}: as it was before setup", file.display())
    } else {
        say!(
            s,
            "  {}: differs from its backup in {}: the agent's own changes since setup, or \
             entries of Descant's there before it",
            file.display(),
            keys.join(", ")
        )
    }
}

fn diff(at: &str, before: Option<&Value>, after: Option<&Value>, keys: &mut Vec<String>) {
    match (before, after) {
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            let names: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for name in names {
                let path = if at.is_empty() {
                    name.clone()
                } else {
                    format!("{at}.{name}")
                };
                diff(&path, a.get(name), b.get(name), keys);
            }
        }
        (a, b) if a == b => {}
        _ => keys.push(if at.is_empty() {
            "the whole file".to_owned()
        } else {
            format!("`{at}`")
        }),
    }
}

/// Writes the registration key if it is absent: 32 random bytes in hex, 0600.
fn write_key(state: &StateDir) -> Result<(), String> {
    let path = state.attended_key();
    if path.exists() {
        return Ok(());
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("drawing a random key: {e}"))?;
    let key = bytes.iter().fold(String::new(), |mut key, b| {
        let _ = write!(key, "{b:02x}");
        key
    });
    let tmp = state.root().join(".attended.key.tmp");
    let made = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(key.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, &path)
    })();
    made.map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Refuses unless the server `descant` in `claude_json` is still `was`, just before `claude`
/// changes it: Claude Code may have written the file since setup read it.
fn server_still(claude_json: &Path, was: Option<&Value>) -> Result<(), String> {
    agent_sets_server(claude_json);
    let now = read_json(claude_json)?.value;
    let server = now
        .as_ref()
        .and_then(|v| v.get("mcpServers")?.get("descant"));
    if server == was {
        Ok(())
    } else {
        Err(format!(
            "{}: the MCP server `descant` changed while setup ran; nothing was changed in it: \
             run again",
            claude_json.display()
        ))
    }
}

/// Runs `claude` with `args`, Claude Code's own writer of `~/.claude.json`.
fn claude(program: &Path, args: &[String]) -> Result<(), String> {
    let out = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("running {}: {e}", program.display()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "`claude {}` failed ({}): {}",
            args.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Takes `setup.lock`, waiting for another setup or removal unless `run.no_wait`: exclusively
/// to make changes; shared to list them, and then only if the lock file is there, so a listing
/// writes nothing.
fn lock(state: &StateDir, run: Run) -> Result<Option<File>, String> {
    let path = state.setup_lock();
    let file = if run.yes {
        state
            .create_private()
            .map_err(|e| format!("refusing to set up: {e}"))?;
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(&path)
    } else {
        match File::open(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            opened => opened,
        }
    }
    .map_err(|e| format!("opening {}: {e}", path.display()))?;
    let taken = match (run.yes, run.no_wait) {
        (true, false) => file.lock().map_err(fs::TryLockError::Error),
        (true, true) => file.try_lock(),
        (false, false) => file.lock_shared().map_err(fs::TryLockError::Error),
        (false, true) => file.try_lock_shared(),
    };
    match taken {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => {
            Err("another setup or removal is running; run again once it ends".to_owned())
        }
        Err(fs::TryLockError::Error(e)) => Err(format!("locking {}: {e}", path.display())),
    }
}

/// Warns of each agent set up or taken out, `claude` and `codex` saying which, while a process of
/// it runs for the Human.
fn running_warning(s: &mut Setup<'_>, claude: bool, codex: bool, pi: bool) -> Result<(), String> {
    for (agent, running, concerned) in [
        ("Claude Code", s.claude_running.clone(), claude),
        ("Codex", s.codex_running.clone(), codex),
        ("pi", s.pi_running.clone(), pi),
    ] {
        if !concerned || running.is_empty() {
            continue;
        }
        let pids: Vec<String> = running.iter().map(u32::to_string).collect();
        let text = format!(
            "warning: {agent} runs (process {}): sessions started before this change run none \
             of it until they are started again",
            pids.join(", ")
        );
        say(s, &text)?;
    }
    Ok(())
}

/// The statements AC-008 of FEAT-003 and AC-010 of FEAT-004 require, in plain words.
fn statements(
    s: &mut Setup<'_>,
    home: Option<&ClaudeCodeHome>,
    codex: Option<&CodexHome>,
    pi: Option<&PiHome>,
) -> Result<(), String> {
    say!(s, "")?;
    say!(s, "What this means:")?;
    say!(
        s,
        "- Descant runs as your user: the daemon, its workers and the entries setup adds act with your rights."
    )?;
    say!(
        s,
        "- Isolation level `none` prevents nothing: a worker at that level can read and write anywhere you can."
    )?;
    say!(
        s,
        "- Isolation level `worktree` contains nothing either: a writer at that level works in a copy of its own, but can write anywhere you can, the team's repository and other copies included. A lease and a scope prevent collisions between cooperating writers, and the checks at handback detect what a writer changed in its own copy, not elsewhere."
    )?;
    say!(
        s,
        "- In a team with work rules, verification runs the command the repository names in .descant/verification.toml, read at each assignment's base commit, as you and with your rights, as if you ran it by hand: reading it at the base keeps a writer from choosing it, not the command from doing harm."
    )?;
    if let Some(home) = home {
        say!(
            s,
            "- Setup installs code into Claude Code: hook entries in {} that run `{} hook claude-code ...` at each session's start and end and each turn's start and end, and the MCP server `descant` in {} that runs `{} mcp --attended ...`. Every Claude Code session you start runs them.",
            home.settings.display(),
            s.descant.display(),
            home.claude_json.display(),
            s.descant.display()
        )?;
    }
    if let Some(codex) = codex {
        say!(
            s,
            "- Setup installs code into Codex: hook entries in {} that run `{} hook codex ...` at each session's start and end and each turn's start, end and interruption, and the MCP server `descant` in {} that runs `{} mcp --attended ...`, its tools approved without asking. Every Codex session you start has the tools.",
            codex.hooks.display(),
            s.descant.display(),
            codex.config.display(),
            s.descant.display()
        )?;
        say!(
            s,
            "- Codex runs these hooks only once trusted: in sessions started with `codex --dangerously-bypass-hook-trust`, which lifts Codex's trust check for every hook of that session, yours and any project's included, or after you trust each of them when Codex asks. Until then a Codex session gets no mail at its turns and is not woken."
        )?;
    }
    if let Some(pi) = pi {
        say!(
            s,
            "- Setup installs code into pi: the loader {} runs Descant's extension, {}, inside every pi session you start, with all that a pi extension can do there; the extension runs `{} pi-found ...` for the tool `found`. Every pi session you start has the tools.",
            pi.loader.display(),
            s.state.pi_extension().display(),
            s.descant.display()
        )?;
    }
    say!(
        s,
        "- The registration key ({}) and the credentials in {} protect nothing from your own processes: any program running as you can read them and act as you in Descant's teams.",
        s.state.attended_key().display(),
        s.state.root().display()
    )?;
    say!(
        s,
        "- Mail to your session is read by it as input and can lead it to act with your rights and your agent configuration (its MCP servers, permission modes and credentials), also in turns a wake starts with no one present, at most ten in a row. Descant does not filter mail."
    )?;
    say!(
        s,
        "- Setup reads each file again just before it replaces it and refuses one that changed; a write by the agent in the moment between that read and the replacement is lost."
    )?;
    Ok(())
}

fn say(s: &mut Setup<'_>, line: &str) -> Result<(), String> {
    writeln!(s.out, "{line}").map_err(|e| e.to_string())
}

/// Ends setup at once, as a kill would, right after `step`, when a test asks for it with
/// `DESCANT_CRASH_AFTER=<step>`; only in a build with the `test-hooks` feature.
fn crash_point(step: &str) {
    #[cfg(feature = "test-hooks")]
    if std::env::var("DESCANT_CRASH_AFTER").is_ok_and(|at| at == step) {
        eprintln!("descant setup: stopping after {step}, as the test asked");
        // No destructor runs and nothing is flushed, as with a kill.
        std::process::exit(86);
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = step;
}

/// Writes `path` as the agent would, after setup's first read of it and before its final one,
/// when a test names it with `DESCANT_AGENT_WRITES=<path>`; only in a build with the `test-hooks`
/// feature.
fn agent_writes(path: &Path) {
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("DESCANT_AGENT_WRITES").is_some_and(|at| Path::new(&at) == path) {
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .truncate(false)
            .open(path)
            .expect("the test's file");
        file.write_all(b"\n").expect("the test's write");
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = path;
}

/// Holds a listing that has read the agent's files until the file `DESCANT_LISTING_HOLD` names
/// exists, so a test can start a setup meanwhile; only with the `test-hooks` feature.
fn listing_read() {
    #[cfg(feature = "test-hooks")]
    if let Some(hold) = std::env::var_os("DESCANT_LISTING_HOLD") {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !Path::new(&hold).exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// Sets the server `descant` in `claude_json` to the JSON in `DESCANT_AGENT_SETS_SERVER`, as
/// Claude Code would, just before setup checks it again; only with the `test-hooks` feature.
fn agent_sets_server(claude_json: &Path) {
    #[cfg(feature = "test-hooks")]
    if let Ok(server) = std::env::var("DESCANT_AGENT_SETS_SERVER") {
        let mut value: Value =
            serde_json::from_slice(&fs::read(claude_json).expect("the test's file")).unwrap();
        value["mcpServers"]["descant"] = serde_json::from_str(&server).unwrap();
        fs::write(claude_json, value.to_string()).expect("the test's write");
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = claude_json;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quoted_command_reads_back_as_its_words() {
        let ours = Ours {
            descant: "/opt/my tools/descant".into(),
            state: "/home/u/it's state".into(),
        };
        let waiter = |command: String| json!({"type": "command", "command": command, "async": true, "asyncRewake": true});
        let found = entry(
            CLAUDE_CODE,
            "Stop",
            &waiter(ours.hook_command("claude-code", "Stop", true)),
        )
        .unwrap();
        assert!(found.wait && found.fits);
        assert_eq!(found.state, "/home/u/it's state");
        let plain = |command: &str| json!({"type": "command", "command": command});
        assert!(
            entry(
                CLAUDE_CODE,
                "Stop",
                &plain("descant hook claude-code Stop --state-dir $HOME/x")
            )
            .is_none()
        );
        assert!(
            entry(
                CLAUDE_CODE,
                "Stop",
                &plain("other hook claude-code Stop --state-dir /x")
            )
            .is_none()
        );
        // Another agent's command, or one under another event, is not Descant's for Claude Code.
        assert!(
            entry(
                CLAUDE_CODE,
                "Stop",
                &plain("descant hook codex Stop --state-dir /x")
            )
            .is_none()
        );
        assert!(
            entry(
                CLAUDE_CODE,
                "SessionStart",
                &plain("descant hook claude-code Stop --state-dir /x")
            )
            .is_none()
        );
        // The waiter without `asyncRewake`, or a synchronous hook made asynchronous, does not fit.
        let waiter_sync = plain("descant hook claude-code Stop --wait --state-dir /x");
        assert!(!entry(CLAUDE_CODE, "Stop", &waiter_sync).unwrap().fits);
        assert!(
            !entry(
                CLAUDE_CODE,
                "Stop",
                &waiter("descant hook claude-code Stop --state-dir /x".into())
            )
            .unwrap()
            .fits
        );
    }

    #[test]
    fn taking_out_leaves_what_was_there_before() {
        let ours = Ours {
            descant: "/bin/descant".into(),
            state: "/s".into(),
        };
        let add_all = |value: &mut Value| {
            for (event, wait) in CLAUDE_CODE_HOOKS {
                add_hook(
                    value,
                    CLAUDE_SETTINGS,
                    event,
                    &ours.hook_command("claude-code", event, wait),
                    wait,
                )
                .unwrap();
            }
        };
        let before = json!({"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "mine"}]}]}});
        let mut value = before.clone();
        add_all(&mut value);
        assert_eq!(ours.ours_only(Some(&value), None).hooks.len(), 5);
        take_out_hooks(CLAUDE_CODE, &mut value, &ours, Some(&before));
        assert_eq!(value, before);
        // Empty lists and objects of the Human's stay; those setup made go.
        for before in [
            json!({"hooks": {"Stop": []}}),
            json!({"hooks": {}}),
            json!({"model": "x"}),
        ] {
            let mut value = before.clone();
            add_all(&mut value);
            take_out_hooks(CLAUDE_CODE, &mut value, &ours, Some(&before));
            assert_eq!(value, before);
        }
        let mut value = json!({});
        add_all(&mut value);
        take_out_hooks(CLAUDE_CODE, &mut value, &ours, None);
        assert_eq!(value, json!({}));
    }
}
