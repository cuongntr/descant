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
pub(super) const CODEX_HOOKS: [&str; 5] = [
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
    pub(super) doc: Option<DocumentMut>,
}

pub(super) fn read_toml(path: &Path) -> Result<ReadToml, String> {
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

/// What setup will do for Codex: each file's new text made before either is written, so a
/// file setup cannot change refuses Codex with nothing written.
pub(super) struct CodexPlan {
    pub(super) home: CodexHome,
    hooks: Read,
    config: ReadToml,
    pub(super) missing: Vec<&'static str>,
    pub(super) server_missing: bool,
    /// `hooks.json` with the missing entries added, when some are.
    new_hooks: Option<Value>,
    /// `config.toml` with the server added, when it is missing.
    new_config: Option<String>,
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
            let why = if names_ours(ours, server) {
                "is this Descant's but not as setup writes it (`default_tools_approval_mode = \
                 \"approve\"` and no other key)"
            } else {
                "is not this Descant's"
            };
            return Err(format!(
                "Codex: an MCP server `descant` is there in {} and {why} ({}); setup changes \
                 nothing for Codex",
                home.config.display(),
                server.to_string().trim().replace('\n', "; ")
            ));
        }
        let missing: Vec<&str> = CODEX_HOOKS
            .into_iter()
            .filter(|event| !found.iter().any(|found| found == event))
            .collect();
        let new_hooks = if missing.is_empty() {
            None
        } else {
            let mut value = hooks.value.clone().unwrap_or_else(|| json!({}));
            for event in &missing {
                let command = ours.hook_command(CODEX, event, false);
                add_hook(&mut value, HOOKS_FILE, event, &command, false)
                    .map_err(|e| format!("Codex: {e}; setup changes nothing for Codex"))?;
            }
            Some(value)
        };
        let new_config = if server.is_none() {
            let mut doc = config.doc.clone().unwrap_or_default();
            add_server(&mut doc, ours, &home.config)?;
            Some(doc.to_string())
        } else {
            None
        };
        Ok(Self {
            server_missing: server.is_none(),
            home,
            hooks,
            config,
            missing,
            new_hooks,
            new_config,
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
    pub(super) fn apply(&self, s: &Setup<'_>) -> Result<(), String> {
        backup_once(&s.state, &self.home.hooks, HOOKS_BACKUP)?;
        crash_point("setup-backup-codex-hooks");
        if let Some(value) = &self.new_hooks {
            write_checked(&self.home.hooks, self.hooks.bytes.as_deref(), value)?;
            crash_point("setup-codex-hooks");
        }
        backup_once(&s.state, &self.home.config, CONFIG_BACKUP)?;
        crash_point("setup-backup-codex-config");
        if let Some(text) = &self.new_config {
            let read = self.config.bytes.as_deref();
            write_bytes_checked(&self.home.config, read, text.as_bytes())?;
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
            .filter(|entry| entry.state == ours.state && entry.fits)
            .collect();
        let server = config
            .doc
            .as_ref()
            .and_then(server_of)
            .filter(|server| names_ours(ours, server))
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
                // Absent before setup and as setup made it: taken away. Anything written since,
                // a comment included, keeps the file.
                (Backup::Absent, _) if read == as_set_up(&DocumentMut::new(), ours).as_deref() => {
                    remove_checked(&self.home.config, read)?;
                }
                // As setup left it, nothing of the Human's written since: put back byte for byte.
                (Backup::Bytes(bytes), Some(before))
                    if read == as_set_up(before, ours).as_deref() =>
                {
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
pub(super) fn server_of(doc: &DocumentMut) -> Option<&Item> {
    doc.get("mcp_servers")?.get("descant")
}

/// Whether `server` names this Descant: a `descant` binary with the arguments `mcp --attended
/// --state-dir <this>`. Removal takes out such a server, whatever else it holds.
pub(super) fn names_ours(ours: &Ours, server: &Item) -> bool {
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
    command && args.is_some_and(|args| args == expected)
}

/// Whether `server` is this Descant's as setup writes it: [`names_ours`], its tools approved,
/// and no key but setup's.
fn is_ours(ours: &Ours, server: &Item) -> bool {
    let Some(table) = server.as_table_like() else {
        return false;
    };
    names_ours(ours, server)
        && table
            .get("default_tools_approval_mode")
            .and_then(Item::as_str)
            == Some("approve")
        && table.iter().all(|(key, _)| SERVER_KEYS.contains(&key))
}

/// The bytes setup writes to `config.toml` given `before`, the file as backed up.
fn as_set_up(before: &DocumentMut, ours: &Ours) -> Option<Vec<u8>> {
    let mut doc = before.clone();
    add_server(&mut doc, ours, Path::new("config.toml")).ok()?;
    Some(doc.to_string().into_bytes())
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
///
/// Every comment in what is taken out, above its header, beside its keys or within its values,
/// is the Human's, not the server's: it moves, one line each, to the table that came next in the
/// file, or to the file's end.
fn take_out_server(doc: &mut DocumentMut, had_servers: bool) {
    let mut comments = String::new();
    // Where the server was: its header's place, else its table's, else before every table.
    let mut at = -1;
    let emptied = match doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut) {
        Some(servers) => {
            if let Some((key, item)) = servers.get_key_value("descant") {
                comments_of(Some(key), item, &mut comments);
                at = position(item).unwrap_or(at);
            }
            servers.remove("descant");
            servers.is_empty()
        }
        None => false,
    };
    if let Some(servers) = doc.get("mcp_servers") {
        at = position(servers).map_or(at, |p| at.max(p));
    }
    if emptied && !had_servers {
        if let Some((key, item)) = doc.get_key_value("mcp_servers") {
            let mut above = String::new();
            comments_of(Some(key), item, &mut above);
            comments.insert_str(0, &above);
        }
        doc.remove("mcp_servers");
    }
    if comments.is_empty() {
        return;
    }
    let mut next = None;
    visit_tables(doc.as_table_mut(), &mut |table| {
        if let Some(p) = table.position().filter(|&p| p > at) {
            next = Some(next.map_or(p, |n: isize| n.min(p)));
        }
    });
    let mut placed = false;
    if let Some(next) = next {
        visit_tables(doc.as_table_mut(), &mut |table| {
            if !placed && table.position() == Some(next) {
                let prefix = raw(table.decor().prefix());
                table.decor_mut().set_prefix(comments.clone() + &prefix);
                placed = true;
            }
        });
    }
    if !placed {
        let trailing = raw(Some(doc.trailing()));
        doc.set_trailing(comments + &trailing);
    }
}

/// The place of `item`'s header in its file, if it is a table with one.
fn position(item: &Item) -> Option<isize> {
    item.as_table().and_then(Table::position)
}

/// Adds to `out` every comment of `item`, named by `key`, one line each.
fn comments_of(key: Option<&toml_edit::Key>, item: &Item, out: &mut String) {
    if let Some(key) = key {
        decor_comments(key.leaf_decor(), out);
        decor_comments(key.dotted_decor(), out);
    }
    match item {
        Item::Table(table) => {
            decor_comments(table.decor(), out);
            for (name, _) in table {
                if let Some((key, item)) = table.get_key_value(name) {
                    comments_of(Some(key), item, out);
                }
            }
        }
        Item::ArrayOfTables(tables) => {
            for table in tables {
                comments_of(None, &Item::Table(table.clone()), out);
            }
        }
        Item::Value(value) => value_comments(value, out),
        Item::None => {}
    }
}

fn value_comments(value: &toml_edit::Value, out: &mut String) {
    decor_comments(value.decor(), out);
    match value {
        toml_edit::Value::Array(array) => {
            for element in array {
                value_comments(element, out);
            }
            raw_comments(array.trailing().as_str(), out);
        }
        toml_edit::Value::InlineTable(table) => {
            for (name, _) in table {
                if let Some((key, item)) = table.get_key_value(name) {
                    comments_of(Some(key), item, out);
                }
            }
            raw_comments(table.trailing().as_str(), out);
        }
        _ => {}
    }
}

fn decor_comments(decor: &toml_edit::Decor, out: &mut String) {
    raw_comments(decor.prefix().and_then(toml_edit::RawString::as_str), out);
    raw_comments(decor.suffix().and_then(toml_edit::RawString::as_str), out);
}

/// Adds each comment in `raw`, the whitespace and comments between a file's items, as a line.
fn raw_comments(raw: Option<&str>, out: &mut String) {
    for line in raw.unwrap_or("").lines() {
        if let Some(at) = line.find('#') {
            out.push_str(line[at..].trim_end());
            out.push('\n');
        }
    }
}

fn raw(text: Option<&toml_edit::RawString>) -> String {
    text.and_then(toml_edit::RawString::as_str)
        .unwrap_or("")
        .to_owned()
}

/// Calls `f` on every table under `table`, those in arrays of tables included.
fn visit_tables(table: &mut Table, f: &mut impl FnMut(&mut Table)) {
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(child) => {
                f(child);
                visit_tables(child, f);
            }
            Item::ArrayOfTables(array) => {
                for child in array.iter_mut() {
                    f(child);
                    visit_tables(child, f);
                }
            }
            Item::None | Item::Value(_) => {}
        }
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
    fn comments_above_the_server_stay_in_the_file() {
        let text = "model = \"o3\"\n\n# mine\n[mcp_servers.descant]\ncommand = \"descant\"\n\n\
                    [tui]\nx = 1\n";
        let mut doc: DocumentMut = text.parse().unwrap();
        take_out_server(&mut doc, false);
        assert_eq!(doc.to_string(), "model = \"o3\"\n# mine\n\n[tui]\nx = 1\n");
        let mut doc: DocumentMut = "# mine\n[mcp_servers.descant]\ncommand = \"d\"\n"
            .parse()
            .unwrap();
        take_out_server(&mut doc, false);
        assert_eq!(doc.to_string(), "# mine\n");
    }

    #[test]
    fn comments_on_the_servers_header_keys_and_values_stay_in_the_file() {
        let text = "[mcp_servers.descant] # header\n# above command\ncommand = \"d\" # beside\n\
                    args = [\"mcp\", # in args\n  \"--attended\"]\n\n[tui]\nx = 1\n";
        let mut doc: DocumentMut = text.parse().unwrap();
        take_out_server(&mut doc, false);
        assert_eq!(
            doc.to_string(),
            "# header\n# above command\n# beside\n# in args\n\n[tui]\nx = 1\n"
        );
        let text = "[mcp_servers]\ndescant = { command = \"d\" } # inline\nother = 1\n";
        let mut doc: DocumentMut = text.parse().unwrap();
        take_out_server(&mut doc, true);
        assert_eq!(doc.to_string(), "[mcp_servers]\nother = 1\n# inline\n");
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
        assert!(!server(base), "its tools not approved");
        assert!(server(&format!(
            "{base}default_tools_approval_mode = \"approve\"\n"
        )));
        assert!(!server(&format!(
            "{base}default_tools_approval_mode = \"prompt\"\n"
        )));
        assert!(!server(&format!("{base}enabled = false\n")));
        assert!(!server(&base.replace("/home/u/state", "/elsewhere")));
        assert!(!server(&base.replace("/opt/my tools/descant", "npx")));
    }
}
