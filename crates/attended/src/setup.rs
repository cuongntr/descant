//! `descant setup` and its removal (FEAT-003 design, "Setup and removal"), for Claude Code.
//!
//! Setup lists what it would change and the statements AC-008 requires, and changes nothing;
//! with `--yes` it writes the registration key, backs each file up once, and adds Descant's
//! entries: hook entries in Claude Code's user `settings.json`, and the MCP server `descant`
//! through `claude mcp add --scope user`, Claude Code's own writer of `~/.claude.json`. Every
//! entry names this state directory, which makes it Descant's. Removal takes out exactly those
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

/// The waiter's `timeout`, in seconds: two hours (FEAT-003 design, "Waking").
const WAITER_TIMEOUT_SECS: u64 = 7200;

/// Writes a line of what setup does, formatted as `format!` does.
macro_rules! say {
    ($s:expr, $($arg:tt)*) => {
        say($s, &format!($($arg)*))
    };
}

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
    /// Where setup says what it does.
    pub out: &'a mut dyn Write,
}

impl std::fmt::Debug for Setup<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Setup")
            .field("descant", &self.descant)
            .field("state", &self.state)
            .field("claude_code", &self.claude_code)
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
    let _lock = if run.yes {
        Some(lock(&s.state, run.no_wait)?)
    } else {
        None
    };
    let Some(home) = s.claude_code.clone().filter(ClaudeCodeHome::found) else {
        say!(
            s,
            "No agent to set up: Claude Code is neither on PATH nor has a home."
        )?;
        return statements(s, None);
    };
    let ours = Ours::new(&s.descant, &s.state);
    let settings = read_json(&home.settings)?;
    let claude_json = read_json(&home.claude_json)?;
    let found = ours.found(settings.value.as_ref(), claude_json.value.as_ref())?;
    let missing: Vec<(&str, bool)> = CLAUDE_CODE_HOOKS
        .into_iter()
        .filter(|entry| !found.hooks.contains(&(entry.0.to_owned(), entry.1)))
        .collect();
    let server_missing = !found.server;
    if server_missing && home.program.is_none() {
        return Err(
            "Claude Code: `claude` is not on PATH, and its MCP server is added only through \
             `claude mcp add`; setup changes nothing for it"
                .to_owned(),
        );
    }

    list_setup(s, &home, &ours, &missing, server_missing)?;
    running_warning(s)?;
    statements(s, Some(&home))?;
    if !run.yes {
        return say!(
            s,
            "Nothing was changed; `descant setup --yes` makes these changes."
        );
    }

    s.state
        .create_private()
        .map_err(|e| format!("refusing to set up: {e}"))?;
    write_key(&s.state)?;
    if !missing.is_empty() {
        backup_once(&s.state, &home.settings, "claude-code-settings.json")?;
        crash_point("setup-backup-settings");
        let mut value = settings.value.clone().unwrap_or_else(|| json!({}));
        for (event, wait) in &missing {
            add_hook(
                &mut value,
                event,
                &ours.hook_command("claude-code", event, *wait),
                *wait,
            )?;
        }
        write_checked(&home.settings, settings.bytes.as_deref(), &value)?;
        crash_point("setup-settings");
    }
    if server_missing {
        backup_once(&s.state, &home.claude_json, "claude-code-claude.json")?;
        crash_point("setup-backup-claude-json");
        let program = home
            .program
            .as_deref()
            .ok_or("Claude Code: `claude` is not on PATH")?;
        let mut args: Vec<String> = ["mcp", "add", "--scope", "user", "descant", "--"]
            .map(str::to_owned)
            .to_vec();
        args.push(s.descant.display().to_string());
        args.extend(ours.server_args());
        claude(program, &args)?;
        crash_point("setup-server");
    }
    say!(
        s,
        "Set up. Claude Code sessions started from now on run Descant's entries."
    )
}

/// Lists Descant's entries naming this state directory; with `run.yes`, takes them out, and
/// the key, then lists every key that differs from the backups.
///
/// # Errors
///
/// What stopped it, in words.
pub fn remove(s: &mut Setup<'_>, run: Run) -> Result<(), String> {
    let _lock = if run.yes {
        Some(lock(&s.state, run.no_wait)?)
    } else {
        None
    };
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
    let key = s.state.attended_key();
    list_removal(s, home.as_ref(), &ours, &found)?;
    running_warning(s)?;
    if !run.yes {
        return say!(
            s,
            "Nothing was changed; `descant setup --remove --yes` takes these out."
        );
    }

    if let (Some(home), Some(settings)) = (&home, &settings)
        && !found.hooks.is_empty()
    {
        let mut value = settings.value.clone().unwrap_or_else(|| json!({}));
        take_out_hooks(&mut value, &ours);
        // Nothing else changed since the backup: the file is put back byte for byte.
        let backup = backup_of(&s.state, "claude-code-settings.json");
        match fs::read(&backup) {
            Ok(bytes) if serde_json::from_slice::<Value>(&bytes).ok().as_ref() == Some(&value) => {
                write_bytes_checked(&home.settings, settings.bytes.as_deref(), &bytes)?;
            }
            _ => write_checked(&home.settings, settings.bytes.as_deref(), &value)?,
        }
        crash_point("remove-settings");
    }
    if let Some(home) = &home
        && found.server
    {
        let Some(program) = &home.program else {
            return Err("Claude Code: `claude` is not on PATH, and its MCP server is taken out only through `claude mcp remove`".to_owned());
        };
        let args = ["mcp", "remove", "--scope", "user", "descant"].map(str::to_owned);
        claude(program, &args)?;
        crash_point("remove-server");
    }
    match fs::remove_file(&key) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("removing {}: {e}", key.display())),
    }
    crash_point("remove-key");
    if let Some(home) = &home {
        for (file, name) in [
            (&home.settings, "claude-code-settings.json"),
            (&home.claude_json, "claude-code-claude.json"),
        ] {
            differences(s, file, name)?;
        }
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
        say!(
            s,
            "    backup, once, before its first change: {}",
            backup_of(&s.state, "claude-code-settings.json").display()
        )?;
    }
    if server_missing {
        say!(
            s,
            "  {}: adds the MCP server `descant` through `claude mcp add --scope user`: {}",
            home.claude_json.display(),
            ours.server_command()
        )?;
        say!(
            s,
            "    backup, once, before its first change: {}",
            backup_of(&s.state, "claude-code-claude.json").display()
        )?;
    } else {
        say!(
            s,
            "  {}: the MCP server `descant` is there",
            home.claude_json.display()
        )?;
    }
    if !s.state.attended_key().exists() {
        say!(
            s,
            "  {}: the registration key, written (0600)",
            s.state.attended_key().display()
        )?;
    }
    Ok(())
}

/// Says what removal takes out.
fn list_removal(
    s: &mut Setup<'_>,
    home: Option<&ClaudeCodeHome>,
    ours: &Ours,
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
            for (event, wait) in &found.hooks {
                say!(
                    s,
                    "    {event}: {}",
                    ours.hook_command("claude-code", event, *wait)
                )?;
            }
        }
        if found.server {
            say!(
                s,
                "  {}: takes out the MCP server `descant` through `claude mcp remove --scope user descant`",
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
    let key = s.state.attended_key();
    if key.exists() {
        say!(s, "  {}: the registration key, removed", key.display())?;
    }
    Ok(())
}

/// Descant's entries for this binary and state directory.
struct Ours {
    descant: String,
    state: String,
}

/// Descant's entries naming this state directory that an agent's files hold.
#[derive(Debug, Default)]
struct Found {
    hooks: BTreeSet<(String, bool)>,
    server: bool,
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
    /// another state directory and a `descant` server not of Descant's form.
    fn found(
        &self,
        settings: Option<&Value>,
        claude_json: Option<&Value>,
    ) -> Result<Found, String> {
        let mut found = Found::default();
        for (event, command) in hook_commands(settings) {
            let Some(hook) = descant_hook(&command) else {
                continue;
            };
            if hook.state != self.state {
                return Err(format!(
                    "Claude Code: the {event} hook `{command}` is Descant's for another state \
                     directory; setup changes nothing for Claude Code"
                ));
            }
            found.hooks.insert((hook.event, hook.wait));
        }
        if let Some(server) = claude_json.and_then(|v| v.get("mcpServers")?.get("descant")) {
            if self.is_our_server(server) {
                found.server = true;
            } else {
                return Err(format!(
                    "Claude Code: an MCP server `descant` is there and is not this Descant's \
                     ({server}); setup changes nothing for Claude Code"
                ));
            }
        }
        Ok(found)
    }

    /// Descant's entries naming this state directory, whatever else is there.
    fn ours_only(&self, settings: Option<&Value>, claude_json: Option<&Value>) -> Found {
        let mut found = Found::default();
        for (_, command) in hook_commands(settings) {
            if let Some(hook) = descant_hook(&command).filter(|h| h.state == self.state) {
                found.hooks.insert((hook.event, hook.wait));
            }
        }
        found.server = claude_json
            .and_then(|v| v.get("mcpServers")?.get("descant"))
            .is_some_and(|server| self.is_our_server(server));
        found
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

/// A hook command of Descant's form: `<descant> hook <agent> <event> [--wait] --state-dir <path>`.
struct DescantHook {
    event: String,
    wait: bool,
    state: String,
}

fn descant_hook(command: &str) -> Option<DescantHook> {
    let words = words(command)?;
    let [program, hook, _agent, event, rest @ ..] = words.as_slice() else {
        return None;
    };
    if !is_descant(program) || hook != "hook" {
        return None;
    }
    let (wait, rest) = match rest {
        [flag, rest @ ..] if flag == "--wait" => (true, rest),
        rest => (false, rest),
    };
    match rest {
        [flag, state] if flag == "--state-dir" => Some(DescantHook {
            event: event.clone(),
            wait,
            state: state.clone(),
        }),
        _ => None,
    }
}

fn is_descant(program: &str) -> bool {
    Path::new(program)
        .file_name()
        .is_some_and(|name| name == "descant")
}

/// Every hook command in `settings`, with its event.
fn hook_commands(settings: Option<&Value>) -> Vec<(String, String)> {
    let mut commands = Vec::new();
    let Some(hooks) = settings
        .and_then(|s| s.get("hooks"))
        .and_then(Value::as_object)
    else {
        return commands;
    };
    for (event, groups) in hooks {
        for group in groups.as_array().into_iter().flatten() {
            for hook in group
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(command) = hook.get("command").and_then(Value::as_str) {
                    commands.push((event.clone(), command.to_owned()));
                }
            }
        }
    }
    commands
}

/// Adds a group running `command` for `event`; the waiter's is asynchronous and wakes the
/// session when it exits 2.
fn add_hook(settings: &mut Value, event: &str, command: &str, wait: bool) -> Result<(), String> {
    let mut hook = json!({"type": "command", "command": command});
    if wait {
        hook["async"] = json!(true);
        hook["asyncRewake"] = json!(true);
        hook["timeout"] = json!(WAITER_TIMEOUT_SECS);
    }
    let not_an_object = || "Claude Code's settings.json is not a JSON object".to_owned();
    let root = settings.as_object_mut().ok_or_else(not_an_object)?;
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("Claude Code's settings.json has `hooks` that is not an object")?;
    hooks
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| {
            format!("Claude Code's settings.json has hooks for {event} that are not a list")
        })?
        .push(json!({"hooks": [hook]}));
    Ok(())
}

/// Takes every hook of Descant's naming this state directory out of `settings`, and each group,
/// list and object that this leaves empty.
fn take_out_hooks(settings: &mut Value, ours: &Ours) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return;
    };
    let ours_named = |hook: &Value| {
        hook.get("command")
            .and_then(Value::as_str)
            .and_then(descant_hook)
            .is_some_and(|h| h.state == ours.state)
    };
    let mut emptied_events = Vec::new();
    for (event, groups) in hooks.iter_mut() {
        let Some(groups) = groups.as_array_mut() else {
            continue;
        };
        let before = groups.len();
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let had = list.len();
            list.retain(|hook| !ours_named(hook));
            had == list.len() || !list.is_empty()
        });
        if groups.is_empty() && before > 0 {
            emptied_events.push(event.clone());
        }
    }
    let had_events = !hooks.is_empty();
    for event in emptied_events {
        hooks.remove(&event);
    }
    if had_events && hooks.is_empty() {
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

/// Lists the keys in which `file` differs from its backup: what the agent rewrote itself.
fn differences(s: &mut Setup<'_>, file: &Path, name: &str) -> Result<(), String> {
    let dir = s.state.setup_backup();
    let before = if dir.join(format!("{name}.absent")).exists() {
        None
    } else {
        match fs::read(dir.join(name)) {
            Ok(bytes) => Some(serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null)),
            // Never changed by setup: nothing to compare.
            Err(_) => return Ok(()),
        }
    };
    let after = read_json(file)?.value;
    let mut keys = Vec::new();
    diff("", before.as_ref(), after.as_ref(), &mut keys);
    if keys.is_empty() {
        say!(s, "  {}: as it was before setup", file.display())
    } else {
        say!(
            s,
            "  {}: differs from its backup in {} (the agent's own changes since setup)",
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

/// Takes `setup.lock`, waiting for another setup or removal unless `no_wait`.
fn lock(state: &StateDir, no_wait: bool) -> Result<File, String> {
    state
        .create_private()
        .map_err(|e| format!("refusing to set up: {e}"))?;
    let path = state.setup_lock();
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("opening {}: {e}", path.display()))?;
    if no_wait {
        match file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                return Err(
                    "another setup or removal is running; run again once it ends".to_owned(),
                );
            }
            Err(fs::TryLockError::Error(e)) => {
                return Err(format!("locking {}: {e}", path.display()));
            }
        }
    } else {
        file.lock()
            .map_err(|e| format!("locking {}: {e}", path.display()))?;
    }
    Ok(file)
}

fn running_warning(s: &mut Setup<'_>) -> Result<(), String> {
    if s.claude_running.is_empty() {
        return Ok(());
    }
    let pids: Vec<String> = s.claude_running.iter().map(u32::to_string).collect();
    let text = format!(
        "warning: Claude Code runs (process {}): sessions started before this change run none of \
         it until they are started again",
        pids.join(", ")
    );
    say(s, &text)
}

/// The statements AC-008 requires, in plain words.
fn statements(s: &mut Setup<'_>, home: Option<&ClaudeCodeHome>) -> Result<(), String> {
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
            .open(path)
            .expect("the test's file");
        file.write_all(b"\n").expect("the test's write");
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = path;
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
        let command = ours.hook_command("claude-code", "Stop", true);
        let hook = descant_hook(&command).unwrap();
        assert_eq!(hook.event, "Stop");
        assert!(hook.wait);
        assert_eq!(hook.state, "/home/u/it's state");
        assert!(descant_hook("descant hook claude-code Stop --state-dir $HOME/x").is_none());
        assert!(descant_hook("other hook claude-code Stop --state-dir /x").is_none());
    }

    #[test]
    fn taking_out_leaves_what_was_there_before() {
        let ours = Ours {
            descant: "/bin/descant".into(),
            state: "/s".into(),
        };
        let before = json!({"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "mine"}]}]}});
        let mut value = before.clone();
        for (event, wait) in CLAUDE_CODE_HOOKS {
            add_hook(
                &mut value,
                event,
                &ours.hook_command("claude-code", event, wait),
                wait,
            )
            .unwrap();
        }
        assert_eq!(ours.ours_only(Some(&value), None).hooks.len(), 5);
        take_out_hooks(&mut value, &ours);
        assert_eq!(value, before);
        let mut bare = json!({"model": "x"});
        add_hook(
            &mut bare,
            "Stop",
            &ours.hook_command("claude-code", "Stop", false),
            false,
        )
        .unwrap();
        take_out_hooks(&mut bare, &ours);
        assert_eq!(bare, json!({"model": "x"}));
    }
}
