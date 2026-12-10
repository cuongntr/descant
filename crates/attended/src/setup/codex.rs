//! Setup and removal for Codex (FEAT-003 design, "Setup and removal"): Descant's hook entries
//! in `hooks.json` and the MCP server `descant` in `config.toml`, both in `CODEX_HOME`, written
//! by setup itself: Codex has no writer of its own for either.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use toml_edit::{Array, DocumentMut, Item, Table, value};

use super::{
    Backup, Entry, Ours, Read, Setup, add_hook, backup_listed, backup_once, crash_point, entries,
    read_json, remove_checked, say, take_out_hooks, write_bytes_checked, write_checked,
};

/// Codex's name in a hook command.
pub(super) const CODEX: &str = "codex";

/// Codex's events that run Descant's hooks.
const CODEX_HOOKS: [&str; 5] = [
    "SessionStart",
    "UserPromptSubmit",
    "Stop",
    "Interrupt",
    "SessionEnd",
];

/// The backups' names of Codex's `hooks.json` and `config.toml`.
pub(super) const HOOKS_BACKUP: &str = "codex-hooks.json";
pub(super) const CONFIG_BACKUP: &str = "codex-config.toml";

const HOOKS_FILE: &str = "Codex's hooks.json";

/// The keys setup writes in `[mcp_servers.descant]`, the only ones an entry of Descant's holds.
const SERVER_KEYS: [&str; 3] = ["command", "args", "default_tools_approval_mode"];

/// Where Codex keeps what setup changes, as its own variable places it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexHome {
    /// `$CODEX_HOME/config.toml`, else `~/.codex/config.toml`.
    pub config: PathBuf,
    /// `hooks.json` beside it.
    pub hooks: PathBuf,
    /// The `codex` program `PATH` finds, if any.
    pub program: Option<PathBuf>,
}

impl CodexHome {
    /// Codex's home given `CODEX_HOME`, `HOME` and `PATH`; `None` without a home.
    #[must_use]
    pub fn from(
        codex_home: Option<PathBuf>,
        home: Option<PathBuf>,
        path: Option<&OsStr>,
    ) -> Option<Self> {
        let program = path.and_then(|path| {
            std::env::split_paths(path)
                .map(|dir| dir.join("codex"))
                .find(|candidate| candidate.is_file())
        });
        let dir = match (codex_home, home) {
            (Some(dir), _) => dir,
            (None, Some(home)) => home.join(".codex"),
            (None, None) => return None,
        };
        Some(Self {
            config: dir.join("config.toml"),
            hooks: dir.join("hooks.json"),
            program,
        })
    }

    /// Whether Codex is there to set up: on `PATH`, or its home present.
    pub(super) fn found(&self) -> bool {
        self.program.is_some() || self.config.parent().is_some_and(Path::exists)
    }
}

/// A `config.toml` as setup read it: its bytes, and their document, `None` when it is absent.
#[derive(Clone)]
pub(super) struct ReadToml {
    bytes: Option<Vec<u8>>,
    doc: Option<DocumentMut>,
}

fn read_toml(path: &Path) -> Result<ReadToml, String> {
    match fs::read(path) {
        Ok(bytes) => {
            let doc = parse_toml(&bytes)
                .map_err(|e| format!("{} is not TOML setup can read: {e}", path.display()))?;
            Ok(ReadToml {
                bytes: Some(bytes),
                doc: Some(doc),
            })
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(ReadToml {
            bytes: None,
            doc: None,
        }),
        Err(e) => Err(format!("reading {}: {e}", path.display())),
    }
}

fn parse_toml(bytes: &[u8]) -> Result<DocumentMut, String> {
    std::str::from_utf8(bytes)
        .map_err(|e| e.to_string())?
        .parse::<DocumentMut>()
        .map_err(|e| e.to_string())
}

/// What setup will do for Codex.
pub(super) struct CodexPlan {
    pub(super) home: CodexHome,
    hooks: Read,
    config: ReadToml,
    missing: Vec<&'static str>,
    server_missing: bool,
}

impl CodexPlan {
    /// What setup adds to `home`, refusing any entry of Descant's naming another state
    /// directory or not of its form, and a server `descant` not of Descant's form.
    pub(super) fn new(ours: &Ours, home: CodexHome) -> Result<Self, String> {
        let hooks = read_json(&home.hooks)?;
        let config = read_toml(&home.config)?;
        let mut found = Vec::new();
        for entry in entries(CODEX, hooks.value.as_ref()) {
            let Entry {
                event,
                command,
                state,
                fits,
                ..
            } = &entry;
            if *state != ours.state {
                return Err(format!(
                    "Codex: the {event} hook `{command}` is Descant's for another state \
                     directory; setup changes nothing for Codex"
                ));
            }
            if !fits {
                return Err(format!(
                    "Codex: the {event} hook `{command}` is not as setup writes it (it is \
                     asynchronous); setup changes nothing for Codex"
                ));
            }
            found.push(entry.event);
        }
        let server = config.doc.as_ref().and_then(server_of);
        if let Some(server) = server
            && !is_ours(ours, server)
        {
            return Err(format!(
                "Codex: an MCP server `descant` is there in {} and is not this Descant's ({}); \
                 setup changes nothing for Codex",
                home.config.display(),
                server.to_string().trim()
            ));
        }
        let missing = CODEX_HOOKS
            .into_iter()
            .filter(|event| !found.iter().any(|found| found == event))
            .collect();
        Ok(Self {
            server_missing: server.is_none(),
            home,
            hooks,
            config,
            missing,
        })
    }

    /// Says what setup adds, and what is there already.
    pub(super) fn list(&self, s: &mut Setup<'_>, ours: &Ours) -> Result<(), String> {
        say(s, "Codex:")?;
        if self.missing.is_empty() {
            say!(
                s,
                "  {}: Descant's hook entries are there",
                self.home.hooks.display()
            )?;
        } else {
            say!(s, "  {}: adds the hook entries", self.home.hooks.display())?;
            for event in &self.missing {
                say!(s, "    {event}: {}", ours.hook_command(CODEX, event, false))?;
            }
        }
        backup_listed(s, HOOKS_BACKUP)?;
        if self.server_missing {
            say!(
                s,
                "  {}: adds the MCP server `descant`, its tools approved without asking: {}",
                self.home.config.display(),
                ours.server_command()
            )?;
        } else {
            say!(
                s,
                "  {}: the MCP server `descant` is there",
                self.home.config.display()
            )?;
        }
        backup_listed(s, CONFIG_BACKUP)
    }

    /// Backs each file up once, then adds what is missing, each file through a new file renamed
    /// into place unless Codex wrote it meanwhile.
    pub(super) fn apply(&self, s: &Setup<'_>, ours: &Ours) -> Result<(), String> {
        backup_once(&s.state, &self.home.hooks, HOOKS_BACKUP)?;
        crash_point("setup-backup-codex-hooks");
        if !self.missing.is_empty() {
            let mut value = self.hooks.value.clone().unwrap_or_else(|| json!({}));
            for event in &self.missing {
                let command = ours.hook_command(CODEX, event, false);
                add_hook(&mut value, HOOKS_FILE, event, &command, false)?;
            }
            write_checked(&self.home.hooks, self.hooks.bytes.as_deref(), &value)?;
            crash_point("setup-codex-hooks");
        }
        backup_once(&s.state, &self.home.config, CONFIG_BACKUP)?;
        crash_point("setup-backup-codex-config");
        if self.server_missing {
            let mut doc = self.config.doc.clone().unwrap_or_default();
            add_server(&mut doc, ours, &self.home.config)?;
            let read = self.config.bytes.as_deref();
            write_bytes_checked(&self.home.config, read, doc.to_string().as_bytes())?;
            crash_point("setup-codex-config");
        }
        Ok(())
    }
}

/// What removal finds of Descant's in Codex's two files.
pub(super) struct CodexRemoval {
    pub(super) home: CodexHome,
    hooks: Read,
    config: ReadToml,
    found: Vec<Entry>,
    server: Option<String>,
}

impl CodexRemoval {
    /// Descant's entries naming this state directory in `home`, whatever else is there.
    pub(super) fn new(ours: &Ours, home: CodexHome) -> Result<Self, String> {
        let hooks = read_json(&home.hooks)?;
        let config = read_toml(&home.config)?;
        let found = entries(CODEX, hooks.value.as_ref())
            .into_iter()
            .filter(|entry| entry.state == ours.state)
            .collect();
        let server = config
            .doc
            .as_ref()
            .and_then(server_of)
            .filter(|server| is_ours(ours, server))
            .map(|server| server.to_string().trim().to_owned());
        Ok(Self {
            home,
            hooks,
            config,
            found,
            server,
        })
    }

    /// Says what removal takes out.
    pub(super) fn list(&self, s: &mut Setup<'_>) -> Result<(), String> {
        say(s, "Codex:")?;
        if self.found.is_empty() {
            say!(
                s,
                "  {}: no hook entry of Descant's",
                self.home.hooks.display()
            )?;
        } else {
            say!(
                s,
                "  {}: takes out the hook entries",
                self.home.hooks.display()
            )?;
            for entry in &self.found {
                say!(s, "    {}: {}", entry.event, entry.command)?;
            }
        }
        match &self.server {
            Some(server) => say!(
                s,
                "  {}: takes out the MCP server `descant`: {}",
                self.home.config.display(),
                server.replace('\n', "; ")
            ),
            None => say!(
                s,
                "  {}: no MCP server of Descant's",
                self.home.config.display()
            ),
        }
    }

    /// Takes out what [`CodexRemoval::new`] found. A file nothing else changed in since its
    /// backup is put back as it was, byte for byte, or taken away if it was absent.
    pub(super) fn apply(&self, s: &Setup<'_>, ours: &Ours) -> Result<(), String> {
        if !self.found.is_empty() {
            let backup = Backup::read(&s.state, HOOKS_BACKUP)?;
            let mut value = self.hooks.value.clone().unwrap_or_else(|| json!({}));
            take_out_hooks(CODEX, &mut value, ours, backup.value().as_ref());
            let read = self.hooks.bytes.as_deref();
            match &backup {
                Backup::Absent if value == json!({}) => remove_checked(&self.home.hooks, read)?,
                Backup::Bytes(bytes) if backup.value().as_ref() == Some(&value) => {
                    write_bytes_checked(&self.home.hooks, read, bytes)?;
                }
                _ => write_checked(&self.home.hooks, read, &value)?,
            }
            crash_point("remove-codex-hooks");
        }
        if self.server.is_some() {
            let backup = Backup::read(&s.state, CONFIG_BACKUP)?;
            let before = match &backup {
                Backup::Bytes(bytes) => parse_toml(bytes).ok(),
                Backup::None | Backup::Absent => None,
            };
            let had_servers = before
                .as_ref()
                .is_some_and(|doc| doc.contains_key("mcp_servers"));
            let mut doc = self.config.doc.clone().unwrap_or_default();
            take_out_server(&mut doc, had_servers);
            let read = self.config.bytes.as_deref();
            match (&backup, &before) {
                (Backup::Absent, _) if doc.as_table().is_empty() => {
                    remove_checked(&self.home.config, read)?;
                }
                (Backup::Bytes(bytes), Some(before)) if toml_json(before) == toml_json(&doc) => {
                    write_bytes_checked(&self.home.config, read, bytes)?;
                }
                _ => write_bytes_checked(&self.home.config, read, doc.to_string().as_bytes())?,
            }
            crash_point("remove-codex-config");
        }
        Ok(())
    }
}

/// The `[mcp_servers.descant]` of `doc`, if any.
fn server_of(doc: &DocumentMut) -> Option<&Item> {
    doc.get("mcp_servers")?.get("descant")
}

/// Whether `server` is this Descant's, as setup writes it: a `descant` binary with the
/// arguments `mcp --attended --state-dir <this>`, and no key but setup's.
fn is_ours(ours: &Ours, server: &Item) -> bool {
    let Some(table) = server.as_table_like() else {
        return false;
    };
    let command = table
        .get("command")
        .and_then(Item::as_str)
        .is_some_and(super::is_descant);
    let args: Option<Vec<&str>> = table
        .get("args")
        .and_then(Item::as_array)
        .and_then(|args| args.iter().map(toml_edit::Value::as_str).collect());
    let expected = ["mcp", "--attended", "--state-dir", ours.state.as_str()];
    command
        && args.is_some_and(|args| args == expected)
        && table.iter().all(|(key, _)| SERVER_KEYS.contains(&key))
}

/// Adds `[mcp_servers.descant]` to `doc`, the file at `path`.
fn add_server(doc: &mut DocumentMut, ours: &Ours, path: &Path) -> Result<(), String> {
    let root = doc.as_table_mut();
    if !root.contains_key("mcp_servers") {
        let mut servers = Table::new();
        servers.set_implicit(true);
        root.insert("mcp_servers", Item::Table(servers));
    }
    let servers = root
        .get_mut("mcp_servers")
        .and_then(Item::as_table_mut)
        .ok_or_else(|| {
            format!(
                "{} has `mcp_servers` that is not a table setup can add to; setup changes \
                 nothing for Codex",
                path.display()
            )
        })?;
    let mut server = Table::new();
    server.insert("command", value(ours.descant.as_str()));
    let mut args = Array::new();
    for arg in ours.server_args() {
        args.push(arg);
    }
    server.insert("args", value(args));
    server.insert("default_tools_approval_mode", value("approve"));
    servers.insert("descant", Item::Table(server));
    Ok(())
}

/// Takes `[mcp_servers.descant]` out of `doc`, with `mcp_servers` when that leaves it empty and
/// the file had none before setup.
fn take_out_server(doc: &mut DocumentMut, had_servers: bool) {
    let emptied = match doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut) {
        Some(servers) => {
            servers.remove("descant");
            servers.is_empty()
        }
        None => false,
    };
    if emptied && !had_servers {
        doc.remove("mcp_servers");
    }
}

/// `doc` as JSON, to compare documents by their keys and values, whatever their layout.
pub(super) fn toml_json(doc: &DocumentMut) -> Value {
    item_json(doc.as_item())
}

/// The JSON of the TOML file `bytes`; `None` when it is not TOML.
pub(super) fn toml_bytes_json(bytes: &[u8]) -> Option<Value> {
    parse_toml(bytes).ok().map(|doc| toml_json(&doc))
}

fn item_json(item: &Item) -> Value {
    match item {
        Item::None => Value::Null,
        Item::Value(v) => value_json(v),
        Item::Table(table) => Value::Object(
            table
                .iter()
                .map(|(key, item)| (key.to_owned(), item_json(item)))
                .collect(),
        ),
        Item::ArrayOfTables(tables) => Value::Array(
            tables
                .iter()
                .map(|table| item_json(&Item::Table(table.clone())))
                .collect(),
        ),
    }
}

fn value_json(v: &toml_edit::Value) -> Value {
    match v {
        toml_edit::Value::String(s) => json!(s.value()),
        toml_edit::Value::Integer(i) => json!(i.value()),
        toml_edit::Value::Float(f) => json!(f.value()),
        toml_edit::Value::Boolean(b) => json!(b.value()),
        toml_edit::Value::Datetime(d) => json!(d.value().to_string()),
        toml_edit::Value::Array(array) => Value::Array(array.iter().map(value_json).collect()),
        toml_edit::Value::InlineTable(table) => Value::Object(
            table
                .iter()
                .map(|(key, v)| (key.to_owned(), value_json(v)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ours() -> Ours {
        Ours {
            descant: "/opt/my tools/descant".into(),
            state: "/home/u/state".into(),
        }
    }

    #[test]
    fn the_server_added_is_ours_and_taken_out_leaves_the_file_as_it_was() {
        let path = Path::new("/c/config.toml");
        for before in [
            "",
            "model = \"o3\"\n",
            "model = \"o3\"\n\n[mcp_servers.other]\ncommand = \"other\"\n",
            "[mcp_servers]\n",
        ] {
            let mut doc: DocumentMut = before.parse().unwrap();
            add_server(&mut doc, &ours(), path).unwrap();
            let text = doc.to_string();
            let doc_again: DocumentMut = text.parse().unwrap();
            assert!(is_ours(&ours(), server_of(&doc_again).unwrap()), "{text}");
            let mut doc = doc_again;
            let had = before
                .parse::<DocumentMut>()
                .unwrap()
                .contains_key("mcp_servers");
            take_out_server(&mut doc, had);
            assert_eq!(
                toml_json(&doc),
                toml_json(&before.parse().unwrap()),
                "{before:?} -> {text}"
            );
        }
    }

    #[test]
    fn a_server_with_more_or_other_keys_is_not_ours() {
        let base = "[mcp_servers.descant]\ncommand = \"/opt/my tools/descant\"\n\
                    args = [\"mcp\", \"--attended\", \"--state-dir\", \"/home/u/state\"]\n";
        let server = |text: &str| {
            let doc: DocumentMut = text.parse().unwrap();
            is_ours(&ours(), server_of(&doc).unwrap())
        };
        assert!(server(base));
        assert!(server(&format!(
            "{base}default_tools_approval_mode = \"approve\"\n"
        )));
        assert!(!server(&format!("{base}enabled = false\n")));
        assert!(!server(&base.replace("/home/u/state", "/elsewhere")));
        assert!(!server(&base.replace("/opt/my tools/descant", "npx")));
    }
}
