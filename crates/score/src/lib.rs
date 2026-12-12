//! Reads TOML score files into `domain::Score`, with findings that carry a line and the valid
//! alternatives (FEAT-002 design, "Scores"; decision D-006).
//!
//! [`check`] reports every finding of a file at once: what the TOML says that this format does
//! not know, and every [`Problem`] `domain` finds in what it means, each at the line it is
//! about. A file with no finding is a [`Score`].
//!
//! ```toml
//! descant_score = 1
//! description = "A lead and peers"
//! founder = "lead"
//!
//! [limits]
//! max_participants = 8
//!
//! [roles.lead]
//! may_message = ["peer"]
//! may_start = ["peer"]
//!
//! [roles.peer]
//! max_instances = 4            # default 1
//! may_message = ["lead", "peer"]
//! permissions = "refuse"       # default; or "allow"
//! isolation = "none"           # default; or "worktree", for a role that may write
//! ```
//!
//! Work rules (FEAT-004 design, "Work rules in a score") add `work` and
//! `require_verification` to a role and `max_writers` to the limits; a score with no `work`
//! in any role is conversation-only. [`notes`] says where work notices travel beyond the
//! score's `may_message` routes.
//!
//! Role cards (FEAT-004 design, "Role cards"; D-015) add `prompt` or `prompt_file` at the top,
//! for every role, and `description` and `prompt` or `prompt_file` to a role. This crate does no
//! I/O: [`prompt_files`] names the files a score refers to, the founding client reads them, and
//! [`check_with`] checks the score with their texts, or why each could not be read.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use descant_domain::score::{
    Isolation, Limits, Permissions, Problem, Right, Role, RoleName, Route, Score, distances,
};
use toml_edit::{Document, Item, Key, TableLike, Value};

/// The format version this build reads.
pub const FORMAT: i64 = 1;

/// The most participants a team has when the score does not say.
pub const DEFAULT_MAX_PARTICIPANTS: u32 = 8;

const TOP_KEYS: &[&str] = &[
    "descant_score",
    "description",
    "founder",
    "limits",
    "roles",
    "prompt",
    "prompt_file",
];
const LIMIT_KEYS: &[&str] = &["max_participants", "max_writers"];
const ROLE_KEYS: &[&str] = &[
    "may_message",
    "may_start",
    "max_instances",
    "permissions",
    "isolation",
    "work",
    "require_verification",
    "description",
    "prompt",
    "prompt_file",
];

/// The most a card may hold, the common text and the role's together, in bytes.
pub const MAX_CARD: usize = 16 * 1024;

/// The most characters a role's description may have, on one line.
pub const MAX_DESCRIPTION: usize = 120;

/// The texts of a score's prompt files, by the path the score gives, as the founding client read
/// them; or why one could not be read, in words.
pub type PromptFiles = BTreeMap<String, Result<String, String>>;

/// What a role's participants are told of it, beside the rules (D-015).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Card {
    /// One line saying what the role is for.
    pub description: Option<String>,
    /// The role's own text.
    pub prompt: Option<String>,
}

/// A score's cards: the text for every role, and each role's own.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cards {
    /// The text put before each role's own.
    pub common: Option<String>,
    /// Each role that has a description or a text of its own.
    pub roles: BTreeMap<RoleName, Card>,
}

/// A score that checks, with its cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The rules.
    pub score: Score,
    /// The cards.
    pub cards: Cards,
}
/// Keys of Phase 3's stall rules: findings that say so, rather than unknown keys.
const STALL_RULE_KEYS: &[&str] = &["stall"];

/// One thing wrong with a score file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Its line, from 1.
    pub line: usize,
    /// Its column, from 1, in characters.
    pub column: usize,
    /// What is wrong, in words.
    pub message: String,
    /// What would be valid in its place; empty when there is no list to give.
    pub alternatives: Vec<String>,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)?;
        if !self.alternatives.is_empty() {
            write!(f, " (valid: {})", self.alternatives.join(", "))?;
        }
        Ok(())
    }
}

/// The text of the shipped score named `name`.
#[must_use]
pub fn shipped(name: &str) -> Option<&'static str> {
    SHIPPED
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, text)| *text)
}

/// The scores that ship with Descant, by name, as their files read.
pub const SHIPPED: [(&str, &str); 5] = [
    ("slp", include_str!("../../../scores/slp.toml")),
    (
        "lead-reviewer",
        include_str!("../../../scores/lead-reviewer.toml"),
    ),
    ("lead-peer", include_str!("../../../scores/lead-peer.toml")),
    ("council", include_str!("../../../scores/council.toml")),
    ("advisor", include_str!("../../../scores/advisor.toml")),
];

/// Reads a score file that names no prompt file: one that does is a finding for each, since
/// their texts are not given.
///
/// # Errors
///
/// Every [`Finding`], in the order of the file.
pub fn check(text: &str) -> Result<Score, Vec<Finding>> {
    check_with(text, &PromptFiles::new()).map(|checked| checked.score)
}

/// Reads a score file with the texts of the prompt files it names.
///
/// # Errors
///
/// Every [`Finding`], in the order of the file: those of the rules, and those of the cards,
/// a prompt file's at the line of its `prompt_file` key.
pub fn check_with(text: &str, files: &PromptFiles) -> Result<Checked, Vec<Finding>> {
    Reader::new(text, files).read()
}

/// The paths a score's `prompt_file` keys give, in the order of the file, each once: what the
/// founding client reads, relative to the score's directory. A score that is not valid TOML
/// names none; a path that could not be inside the score's directory is left out, and
/// [`check_with`] says why.
#[must_use]
pub fn prompt_files(text: &str) -> Vec<String> {
    let Ok(document) = Document::parse(text) else {
        return Vec::new();
    };
    let top = document.as_table();
    let mut tables: Vec<&dyn TableLike> = vec![top];
    if let Some(roles) = top.get("roles").and_then(Item::as_table_like) {
        tables.extend(roles.iter().filter_map(|(_, item)| item.as_table_like()));
    }
    let mut paths: Vec<String> = Vec::new();
    for table in tables {
        if let Some(path) = table.get("prompt_file").and_then(Item::as_str)
            && inside(path)
            && !paths.iter().any(|p| p == path)
        {
            paths.push(path.to_owned());
        }
    }
    paths
}

/// Whether `path` can only name something inside the score's directory: relative, not empty,
/// and with no `..`, `.` or empty component.
fn inside(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The prompt files of the shipped score `name`, as embedded in the binary.
#[must_use]
pub fn shipped_prompts(name: &str) -> PromptFiles {
    SHIPPED_PROMPTS
        .iter()
        .filter(|(score, _, _)| *score == name)
        .map(|(_, path, text)| ((*path).to_owned(), Ok((*text).to_owned())))
        .collect()
}

/// The prompt files of the shipped scores: the score, the path its `prompt_file` gives, the
/// text.
pub const SHIPPED_PROMPTS: [(&str, &str, &str); 12] = [
    (
        "slp",
        "cards/slp/supervisor.md",
        include_str!("../../../scores/cards/slp/supervisor.md"),
    ),
    (
        "slp",
        "cards/slp/lead.md",
        include_str!("../../../scores/cards/slp/lead.md"),
    ),
    (
        "slp",
        "cards/slp/peer.md",
        include_str!("../../../scores/cards/slp/peer.md"),
    ),
    (
        "lead-reviewer",
        "cards/lead-reviewer/lead.md",
        include_str!("../../../scores/cards/lead-reviewer/lead.md"),
    ),
    (
        "lead-reviewer",
        "cards/lead-reviewer/peer.md",
        include_str!("../../../scores/cards/lead-reviewer/peer.md"),
    ),
    (
        "lead-reviewer",
        "cards/lead-reviewer/reviewer.md",
        include_str!("../../../scores/cards/lead-reviewer/reviewer.md"),
    ),
    (
        "lead-peer",
        "cards/lead-peer/lead.md",
        include_str!("../../../scores/cards/lead-peer/lead.md"),
    ),
    (
        "lead-peer",
        "cards/lead-peer/peer.md",
        include_str!("../../../scores/cards/lead-peer/peer.md"),
    ),
    (
        "council",
        "cards/council/chair.md",
        include_str!("../../../scores/cards/council/chair.md"),
    ),
    (
        "council",
        "cards/council/member.md",
        include_str!("../../../scores/cards/council/member.md"),
    ),
    (
        "advisor",
        "cards/advisor/principal.md",
        include_str!("../../../scores/cards/advisor/principal.md"),
    ),
    (
        "advisor",
        "cards/advisor/advisor.md",
        include_str!("../../../scores/cards/advisor/advisor.md"),
    ),
];

/// What a valid score does that its author may not expect: one line for each pair of roles
/// between which work notices travel but `may_message` lets no mail travel.
#[must_use]
pub fn notes(score: &Score) -> Vec<String> {
    score
        .notice_routes_outside_messages()
        .into_iter()
        .map(|(from, to)| {
            format!(
                "work notices go from `{from}` to `{to}`, which `may_message` does not allow \
                 for mail"
            )
        })
        .collect()
}

/// Where each name a [`Problem`] can be about is in the file.
#[derive(Debug, Default)]
struct Spans {
    founder: Option<Range<usize>>,
    max_participants: Option<Range<usize>>,
    max_writers: Option<Range<usize>>,
    roles_key: Option<Range<usize>>,
    role: BTreeMap<RoleName, Range<usize>>,
    max_instances: BTreeMap<RoleName, Range<usize>>,
    require_verification: BTreeMap<RoleName, Range<usize>>,
    isolation: BTreeMap<RoleName, Range<usize>>,
    /// Where each right is listed in a role's `work`.
    right: BTreeMap<(RoleName, Right), Range<usize>>,
    entry: BTreeMap<(RoleName, Route, RoleName), Range<usize>>,
    /// Route entries of roles whose own name is not valid: `domain` never sees them, so
    /// their targets are checked here.
    orphans: Vec<(String, Route, RoleName, Option<Range<usize>>)>,
}

struct Reader<'t> {
    text: &'t str,
    files: &'t PromptFiles,
    cards: Cards,
    /// Where each text of the cards was given, for a card over the limit.
    card_spans: BTreeMap<Option<RoleName>, Option<Range<usize>>>,
    findings: Vec<(usize, Finding)>,
    spans: Spans,
    /// Entry spans of the role being read when its name is not valid.
    last_entry_span: BTreeMap<(Route, RoleName), Option<Range<usize>>>,
}

impl<'t> Reader<'t> {
    fn new(text: &'t str, files: &'t PromptFiles) -> Self {
        Self {
            text,
            files,
            cards: Cards::default(),
            card_spans: BTreeMap::new(),
            findings: Vec::new(),
            spans: Spans::default(),
            last_entry_span: BTreeMap::new(),
        }
    }

    fn read(mut self) -> Result<Checked, Vec<Finding>> {
        let document = match Document::parse(self.text) {
            Ok(document) => document,
            Err(e) => {
                let at = e.span().map_or(0, |span| span.start);
                let message = format!("not valid TOML: {}", e.message().trim_end());
                self.find(Some(at..at), message, Vec::new());
                return Err(self.finish());
            }
        };
        let top = document.as_table();
        self.unknown_keys(top, TOP_KEYS, "the score");

        self.format_version(top);
        if let Some(item) = top.get("description")
            && item.as_str().is_none()
        {
            self.find(
                item.span(),
                "`description` is text, in quotes".into(),
                Vec::new(),
            );
        }
        self.cards.common = self.prompt(top, None, "the score");
        let founder = self.founder(top);
        let limits = self.limits(top);
        let max_participants = limits.max_participants;
        let roles = self.roles(top);

        // Without a founder, the rules can still be checked; whether a role is reachable
        // cannot, so that problem is left out rather than reported against a guess.
        let (founder, guessed) = match founder {
            Some(founder) => (founder, false),
            None => match roles.keys().next() {
                Some(any) => (any.clone(), true),
                None => (RoleName::new("founder").expect("a valid name"), true),
            },
        };
        let role_names: Vec<String> = roles.keys().map(ToString::to_string).collect();
        // The roles that could start an unreachable one: those a chain of starts reaches. Each
        // alternative is a whole fix: where the role `d` starts away has no place left for one
        // more, it says the limit that would make room (`d + 2` places).
        // When the founder's own role allows no one, every fix also needs that one.
        let founder_held = roles.get(&founder).is_none_or(|r| r.max_instances > 0);
        let also = if founder_held {
            String::new()
        } else {
            format!(" once `{founder}` allows an instance")
        };
        let starters: Vec<String> = distances(&founder, &roles)
            .into_iter()
            .map(|(role, starts)| {
                let places = starts + 2;
                if places <= max_participants {
                    format!("may_start of `{role}`{also}")
                } else {
                    format!(
                        "may_start of `{role}` with `max_participants = {places}` or more{also}"
                    )
                }
            })
            .collect();
        self.orphan_routes(&roles, &role_names);
        self.card_sizes();
        match Score::new(founder, limits, roles) {
            Ok(score) if self.findings.is_empty() => {
                return Ok(Checked {
                    score,
                    cards: self.cards,
                });
            }
            Ok(_) => {}
            Err(problems) => {
                for problem in problems {
                    let unreachable = matches!(
                        problem,
                        Problem::Unreachable(_) | Problem::BeyondLimit { .. }
                    );
                    let undefined_founder = matches!(problem, Problem::UndefinedFounder(_));
                    if guessed && (unreachable || undefined_founder) {
                        continue;
                    }
                    self.problem(&problem, &role_names, &starters);
                }
            }
        }
        Err(self.finish())
    }

    fn finish(mut self) -> Vec<Finding> {
        self.findings.sort_by_key(|(at, _)| *at);
        self.findings.into_iter().map(|(_, f)| f).collect()
    }

    /// Records a finding at `span`, or at the start of the file when there is none.
    fn find(&mut self, span: Option<Range<usize>>, message: String, alternatives: Vec<String>) {
        let at = span.map_or(0, |span| span.start).min(self.text.len());
        let before = &self.text[..at];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        self.findings.push((
            at,
            Finding {
                line,
                column,
                message,
                alternatives,
            },
        ));
    }

    fn unknown_keys(&mut self, table: &dyn TableLike, known: &[&str], within: &str) {
        for (name, _) in table.iter() {
            if known.contains(&name) {
                continue;
            }
            let span = table.get_key_value(name).and_then(|(key, _)| key.span());
            if STALL_RULE_KEYS.contains(&name) {
                self.find(
                    span,
                    format!(
                        "`{name}` declares stall rules, which come in Phase 3; this Descant \
                         does not read them, so remove it"
                    ),
                    Vec::new(),
                );
            } else if name == "work" {
                self.find(
                    span,
                    format!(
                        "`work` belongs in each role, as the list of its rights, not in {within}"
                    ),
                    strings(&right_names()),
                );
            } else {
                self.find(
                    span,
                    format!("unknown key `{name}` in {within}"),
                    strings(known),
                );
            }
        }
    }

    fn format_version(&mut self, top: &dyn TableLike) {
        match top.get_key_value("descant_score") {
            None => self.find(
                None,
                format!("the score does not say its format: add `descant_score = {FORMAT}`"),
                Vec::new(),
            ),
            Some((_, item)) => match item.as_integer() {
                Some(FORMAT) => {}
                Some(other) => self.find(
                    item.span(),
                    format!(
                        "this Descant reads score format {FORMAT}, and this file is format \
                         {other}; use a Descant that reads it"
                    ),
                    vec![FORMAT.to_string()],
                ),
                None => self.find(
                    item.span(),
                    "`descant_score` is a number".into(),
                    vec![FORMAT.to_string()],
                ),
            },
        }
    }

    fn founder(&mut self, top: &dyn TableLike) -> Option<RoleName> {
        let Some((_, item)) = top.get_key_value("founder") else {
            self.find(
                None,
                "the score does not say which role the founder takes: add `founder = \"<role>\"`"
                    .into(),
                Vec::new(),
            );
            return None;
        };
        self.spans.founder = item.span();
        self.role_name(item.as_value(), item.span(), "`founder`")
    }

    /// A role name from a string value, or a finding.
    fn role_name(
        &mut self,
        value: Option<&Value>,
        span: Option<Range<usize>>,
        what: &str,
    ) -> Option<RoleName> {
        let Some(text) = value.and_then(Value::as_str) else {
            self.find(
                span,
                format!("{what} is a role name, in quotes"),
                Vec::new(),
            );
            return None;
        };
        let name = RoleName::new(text);
        if name.is_none() {
            self.find(span, bad_name(text), Vec::new());
        }
        name
    }

    fn limits(&mut self, top: &dyn TableLike) -> Limits {
        let mut limits = Limits {
            max_participants: DEFAULT_MAX_PARTICIPANTS,
            max_writers: None,
        };
        let Some(item) = top.get("limits") else {
            return limits;
        };
        let Some(table) = item.as_table_like() else {
            self.find(item.span(), "`limits` is a table".into(), Vec::new());
            return limits;
        };
        self.unknown_keys(table, LIMIT_KEYS, "`limits`");
        if let Some(item) = table.get("max_participants") {
            self.spans.max_participants = item.span();
            if let Some(count) = self.count(item, "`max_participants`") {
                limits.max_participants = count;
            }
        }
        if let Some(item) = table.get("max_writers") {
            self.spans.max_writers = item.span();
            // A malformed limit is a finding of its own; the score is judged as if it were 3.
            limits.max_writers = Some(
                self.count(item, "`max_writers`")
                    .unwrap_or(descant_domain::score::DEFAULT_MAX_WRITERS),
            );
        }
        limits
    }

    /// A whole number of 0 or more, or a finding. Zero is left to `domain` to judge.
    fn count(&mut self, item: &Item, what: &str) -> Option<u32> {
        let number = item.as_integer().and_then(|n| u32::try_from(n).ok());
        if number.is_none() {
            self.find(
                item.span(),
                format!("{what} is a whole number of 0 or more"),
                Vec::new(),
            );
        }
        number
    }

    fn roles(&mut self, top: &dyn TableLike) -> BTreeMap<RoleName, Role> {
        let mut roles = BTreeMap::new();
        let Some((key, item)) = top.get_key_value("roles") else {
            return roles;
        };
        self.spans.roles_key = key.span();
        let Some(table) = item.as_table_like() else {
            self.find(
                item.span(),
                "`roles` is a table of roles".into(),
                Vec::new(),
            );
            return roles;
        };
        for (text, item) in table.iter() {
            let key_span = table.get_key_value(text).and_then(|(k, _)| k.span());
            let name = RoleName::new(text);
            match (&name, key_span.clone()) {
                (None, span) => self.find(span, bad_name(text), Vec::new()),
                (Some(name), Some(span)) => {
                    self.spans.role.insert(name.clone(), span);
                }
                (Some(_), None) => {}
            }
            let Some(declared) = item.as_table_like() else {
                self.find(key_span, format!("role `{text}` is a table"), Vec::new());
                continue;
            };
            // A badly named role is still read, for its own findings; it joins no score.
            let role = self.role(text, name.as_ref(), declared);
            if name.is_none() && role.max_instances == 0 {
                let span = declared.get("max_instances").and_then(Item::span);
                self.find(span, no_instances(text), Vec::new());
            }
            if name.is_none() {
                for (route, names) in [
                    (Route::Message, &role.may_message),
                    (Route::Start, &role.may_start),
                ] {
                    for target in names {
                        let span = self
                            .last_entry_span
                            .remove(&(route, target.clone()))
                            .flatten();
                        self.spans
                            .orphans
                            .push((text.to_owned(), route, target.clone(), span));
                    }
                }
            }
            if let Some(name) = name {
                roles.insert(name, role);
            }
        }
        roles
    }

    /// Reads a role's table. `name` is `None` when `label` is not a valid role name: its
    /// findings are still reported, and nothing about it is kept for `domain`'s problems.
    fn role(&mut self, label: &str, name: Option<&RoleName>, table: &dyn TableLike) -> Role {
        self.unknown_keys(table, ROLE_KEYS, &format!("role `{label}`"));
        let mut role = Role {
            may_message: self.route(name, Route::Message, table.get_key_value("may_message")),
            may_start: self.route(name, Route::Start, table.get_key_value("may_start")),
            ..Role::default()
        };
        if let Some(item) = table.get("max_instances") {
            if let (Some(name), Some(span)) = (name, item.span()) {
                self.spans.max_instances.insert(name.clone(), span);
            }
            role.max_instances = self.count(item, "`max_instances`").unwrap_or(1);
        }
        if let Some(item) = table.get("permissions") {
            match item.as_str() {
                Some("refuse") => role.permissions = Permissions::Refuse,
                Some("allow") => role.permissions = Permissions::Allow,
                _ => self.find(
                    item.span(),
                    format!("unknown `permissions` for role `{label}`"),
                    strings(&["refuse", "allow"]),
                ),
            }
        }
        let levels: Vec<String> = Isolation::ALL.map(|l| l.name().to_owned()).to_vec();
        if let Some(item) = table.get("isolation") {
            if let (Some(name), Some(span)) = (name, item.span()) {
                self.spans.isolation.insert(name.clone(), span);
            }
            match item.as_str() {
                Some(text) if Isolation::named(text).is_some() => {
                    role.isolation = Isolation::named(text).unwrap_or_default();
                }
                Some("sandbox") => self.find(
                    item.span(),
                    "isolation `sandbox` comes in Phase 4".to_owned(),
                    levels,
                ),
                _ => self.find(
                    item.span(),
                    format!("unknown `isolation` for role `{label}`"),
                    levels,
                ),
            }
        }
        if let Some(item) = table.get("require_verification") {
            if let (Some(name), Some(span)) = (name, item.span()) {
                self.spans.require_verification.insert(name.clone(), span);
            }
            match item.as_bool() {
                Some(value) => role.require_verification = value,
                None => self.find(
                    item.span(),
                    "`require_verification` is `true` or `false`".to_owned(),
                    strings(&["true", "false"]),
                ),
            }
        }
        if let Some((key, item)) = table.get_key_value("work") {
            role.work = self.work(label, name, key, item);
        }
        let description = self.description(table, label);
        let prompt = self.prompt(table, name, &format!("role `{label}`"));
        if let Some(name) = name
            && (description.is_some() || prompt.is_some())
        {
            self.cards.roles.insert(
                name.clone(),
                Card {
                    description,
                    prompt,
                },
            );
        }
        role
    }

    /// A role's `description`: one line of at most [`MAX_DESCRIPTION`] characters.
    fn description(&mut self, table: &dyn TableLike, label: &str) -> Option<String> {
        let item = table.get("description")?;
        let Some(text) = item.as_str() else {
            self.find(
                item.span(),
                format!("the `description` of role `{label}` is text, in quotes"),
                Vec::new(),
            );
            return None;
        };
        if text.contains(['\n', '\r']) {
            self.find(
                item.span(),
                format!("the `description` of role `{label}` is one line"),
                Vec::new(),
            );
            return None;
        }
        let length = text.chars().count();
        if length > MAX_DESCRIPTION {
            self.find(
                item.span(),
                format!(
                    "the `description` of role `{label}` has {length} characters, more than \
                     {MAX_DESCRIPTION}"
                ),
                Vec::new(),
            );
            return None;
        }
        Some(text.to_owned())
    }

    /// The text `prompt` or `prompt_file` gives in `table`: the score's own when `role` is
    /// `None`. A prompt file's text is the one given in `files`.
    fn prompt(
        &mut self,
        table: &dyn TableLike,
        role: Option<&RoleName>,
        within: &str,
    ) -> Option<String> {
        let inline = table.get("prompt");
        let file = table.get("prompt_file");
        if let (Some(_), Some(file)) = (inline, file) {
            self.find(
                file.span(),
                format!("{within} has both `prompt` and `prompt_file`: keep one"),
                Vec::new(),
            );
            return None;
        }
        let (text, span) = if let Some(item) = inline {
            let Some(text) = item.as_str() else {
                self.find(
                    item.span(),
                    format!("the `prompt` of {within} is text, in quotes"),
                    Vec::new(),
                );
                return None;
            };
            (text.to_owned(), item.span())
        } else {
            let item = file?;
            let Some(path) = item.as_str() else {
                self.find(
                    item.span(),
                    format!("the `prompt_file` of {within} is a path, in quotes"),
                    Vec::new(),
                );
                return None;
            };
            if !inside(path) {
                self.find(
                    item.span(),
                    format!(
                        "prompt file `{path}` of {within} is not inside the score's directory: \
                         give a relative path with no `.` or `..`"
                    ),
                    Vec::new(),
                );
                return None;
            }
            match self.files.get(path) {
                Some(Ok(text)) => (text.clone(), item.span()),
                Some(Err(why)) => {
                    self.find(
                        item.span(),
                        format!("prompt file `{path}` of {within}: {why}"),
                        Vec::new(),
                    );
                    return None;
                }
                None => {
                    self.find(
                        item.span(),
                        format!("prompt file `{path}` of {within} was not read with the score"),
                        Vec::new(),
                    );
                    return None;
                }
            }
        };
        if role.is_some() || within == "the score" {
            self.card_spans.insert(role.cloned(), span);
        }
        Some(text)
    }

    /// A finding for each card over [`MAX_CARD`]: the common text alone, at its key; or the
    /// common text and a role's own together, at the role's.
    fn card_sizes(&mut self) {
        let common = self.cards.common.as_ref().map_or(0, String::len);
        if common > MAX_CARD {
            let span = self.card_spans.get(&None).cloned().flatten();
            self.find(
                span,
                format!(
                    "the score's common prompt is {common} bytes, more than a card's {MAX_CARD}"
                ),
                Vec::new(),
            );
            return;
        }
        let over: Vec<(RoleName, usize)> = self
            .cards
            .roles
            .iter()
            .filter_map(|(name, card)| {
                let size = common + card.prompt.as_ref().map_or(0, String::len);
                (size > MAX_CARD).then(|| (name.clone(), size))
            })
            .collect();
        for (name, size) in over {
            let span = self.card_spans.get(&Some(name.clone())).cloned().flatten();
            self.find(
                span,
                format!(
                    "the card of role `{name}`, the common prompt and its own, is {size} bytes, \
                     more than {MAX_CARD}"
                ),
                Vec::new(),
            );
        }
    }

    /// A role's rights, from its `work` list.
    fn work(
        &mut self,
        label: &str,
        role: Option<&RoleName>,
        key: &Key,
        item: &Item,
    ) -> BTreeSet<Right> {
        let mut rights = BTreeSet::new();
        let Some(array) = item.as_array() else {
            self.find(
                item.span().or_else(|| key.span()),
                "`work` is a list of rights".to_owned(),
                strings(&right_names()),
            );
            return rights;
        };
        for value in array {
            let right = value.as_str().and_then(Right::named);
            let Some(right) = right else {
                let message = match value.as_str() {
                    Some(text) => format!("unknown right `{text}` in the work of role `{label}`"),
                    None => format!(
                        "each right in `work` is a name, in quotes, not {}",
                        value.type_name()
                    ),
                };
                self.find(value.span(), message, strings(&right_names()));
                continue;
            };
            if !rights.insert(right) {
                self.find(
                    value.span(),
                    format!("`{right}` is listed twice in `work`"),
                    Vec::new(),
                );
                continue;
            }
            if let (Some(role), Some(span)) = (role, value.span()) {
                self.spans.right.insert((role.clone(), right), span);
            }
        }
        rights
    }

    fn route(
        &mut self,
        role: Option<&RoleName>,
        route: Route,
        entry: Option<(&Key, &Item)>,
    ) -> std::collections::BTreeSet<RoleName> {
        let mut names = std::collections::BTreeSet::new();
        let Some((key, item)) = entry else {
            return names;
        };
        let Some(array) = item.as_array() else {
            self.find(
                item.span().or_else(|| key.span()),
                format!("`{}` is a list of role names", key.get()),
                Vec::new(),
            );
            return names;
        };
        for value in array {
            if let Some(name) = self.role_name(Some(value), value.span(), "each entry") {
                if names.contains(&name) {
                    self.find(
                        value.span(),
                        format!("`{name}` is listed twice in `{}`", key.get()),
                        Vec::new(),
                    );
                    continue;
                }
                match (role, value.span()) {
                    (Some(role), Some(span)) => {
                        self.spans
                            .entry
                            .insert((role.clone(), route, name.clone()), span);
                    }
                    (None, span) => {
                        self.last_entry_span.insert((route, name.clone()), span);
                    }
                    (Some(_), None) => {}
                }
                names.insert(name);
            }
        }
        names
    }

    /// Route targets of badly named roles that name no defined role.
    fn orphan_routes(&mut self, roles: &BTreeMap<RoleName, Role>, names: &[String]) {
        let orphans = std::mem::take(&mut self.spans.orphans);
        for (label, route, target, span) in orphans {
            if !roles.contains_key(&target) {
                self.find(span, undefined(&label, route, &target), names.to_vec());
            }
        }
    }

    fn problem(&mut self, problem: &Problem, roles: &[String], starters: &[String]) {
        let spans = &self.spans;
        let (span, message, alternatives) = match problem {
            Problem::NoRoles => (
                spans.roles_key.clone(),
                "the score defines no role: add a table such as `[roles.lead]`".to_owned(),
                Vec::new(),
            ),
            Problem::UndefinedFounder(name) => (
                spans.founder.clone(),
                format!("the founder takes role `{name}`, which the score does not define"),
                roles.to_vec(),
            ),
            Problem::UndefinedRole { role, route, name } => (
                spans
                    .entry
                    .get(&(role.clone(), *route, name.clone()))
                    .cloned(),
                undefined(role.as_str(), *route, name),
                roles.to_vec(),
            ),
            Problem::Unreachable(name) => (
                spans.role.get(name).cloned(),
                format!(
                    "no participant can ever hold role `{name}`: the founder does not take it and \
                     no chain of may_start from the founder reaches it"
                ),
                starters.to_vec(),
            ),
            Problem::BeyondLimit { role, places } => (
                spans.role.get(role).cloned(),
                format!(
                    "role `{role}` takes {} starts from the founder, so {places} places, more \
                     than `max_participants` allows",
                    places - 1
                ),
                vec![format!(
                    "`max_participants = {places}` or more, in `[limits]`"
                )],
            ),
            Problem::NoInstances(name) => (
                spans
                    .max_instances
                    .get(name)
                    .cloned()
                    .or_else(|| spans.role.get(name).cloned()),
                no_instances(name.as_str()),
                Vec::new(),
            ),
            Problem::NoParticipants => (
                spans.max_participants.clone(),
                "the team allows no participant: `max_participants` must be 1 or more".to_owned(),
                Vec::new(),
            ),
            work @ (Problem::VerificationWithoutDecide(_)
            | Problem::IsolationWithoutWrite(_)
            | Problem::WritersWithoutWork
            | Problem::NoWriterPlaces
            | Problem::MissingRight(_)
            | Problem::FounderWrites(_)) => work_finding(spans, work, roles),
        };
        self.find(span, message, alternatives);
    }
}

/// Where a work-rule [`Problem`] is, what it says and its alternatives.
fn work_finding(
    spans: &Spans,
    problem: &Problem,
    roles: &[String],
) -> (Option<Range<usize>>, String, Vec<String>) {
    match problem {
        Problem::VerificationWithoutDecide(name) => (
            spans.require_verification.get(name).cloned(),
            format!(
                "role `{name}` requires verification of its acceptances, but may not decide: \
                 add `decide` to its `work` or remove `require_verification`"
            ),
            Vec::new(),
        ),
        Problem::IsolationWithoutWrite(name) => (
            spans.isolation.get(name).cloned(),
            format!(
                "role `{name}` has an isolation level, but may not write: add `write` to its \
                 `work` or use `isolation = \"none\"`"
            ),
            Vec::new(),
        ),
        Problem::WritersWithoutWork => (
            spans.max_writers.clone(),
            "`max_writers` limits leases, and no role of this score has work rules: remove it \
             or give roles their `work`"
                .to_owned(),
            Vec::new(),
        ),
        Problem::NoWriterPlaces => (
            spans.max_writers.clone(),
            "the team allows no writer: `max_writers` must be 1 or more".to_owned(),
            Vec::new(),
        ),
        Problem::MissingRight(right) => (
            spans.roles_key.clone(),
            format!(
                "the score has work rules, but no role may `{right}`: add it to a role's \
                 `work`"
            ),
            roles.to_vec(),
        ),
        Problem::FounderWrites(name) => (
            spans
                .right
                .get(&(name.clone(), Right::Write))
                .cloned()
                .or_else(|| spans.role.get(name).cloned()),
            format!(
                "role `{name}` is the founder's, which the Human holds, and the Human holds no \
                 lease: remove `write` from its `work`"
            ),
            Vec::new(),
        ),
        other => (None, format!("{other:?}"), Vec::new()),
    }
}

fn no_instances(role: &str) -> String {
    format!("role `{role}` allows no instance: `max_instances` must be 1 or more")
}

fn undefined(role: &str, route: Route, name: &RoleName) -> String {
    let verb = match route {
        Route::Message => "may message",
        Route::Start => "may start",
    };
    format!("role `{role}` {verb} `{name}`, which the score does not define")
}

fn bad_name(text: &str) -> String {
    format!(
        "`{text}` is not a role name: use lowercase letters, digits and `-`, starting with a \
         letter"
    )
}

fn right_names() -> Vec<&'static str> {
    Right::ALL.iter().map(|r| r.name()).collect()
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}
