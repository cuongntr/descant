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
//! isolation = "none"           # default; the only level in Phase 1
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;

use descant_domain::score::{
    Isolation, Permissions, Problem, Role, RoleName, Route, Score, distances,
};
use toml_edit::{Document, Item, Key, TableLike, Value};

/// The format version this build reads.
pub const FORMAT: i64 = 1;

/// The most participants a team has when the score does not say.
pub const DEFAULT_MAX_PARTICIPANTS: u32 = 8;

const TOP_KEYS: &[&str] = &["descant_score", "description", "founder", "limits", "roles"];
const LIMIT_KEYS: &[&str] = &["max_participants"];
const ROLE_KEYS: &[&str] = &[
    "may_message",
    "may_start",
    "max_instances",
    "permissions",
    "isolation",
];
/// Keys of Phase 2's work rules: findings that say so, rather than unknown keys.
const WORK_RULE_KEYS: &[&str] = &["work"];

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

/// The four scores that ship with Descant, by name, as their files read.
pub const SHIPPED: [(&str, &str); 4] = [
    ("slp", include_str!("../../../scores/slp.toml")),
    ("lead-peer", include_str!("../../../scores/lead-peer.toml")),
    ("council", include_str!("../../../scores/council.toml")),
    ("advisor", include_str!("../../../scores/advisor.toml")),
];

/// Reads a score file.
///
/// # Errors
///
/// Every [`Finding`], in the order of the file.
pub fn check(text: &str) -> Result<Score, Vec<Finding>> {
    Reader::new(text).read()
}

/// Where each name a [`Problem`] can be about is in the file.
#[derive(Debug, Default)]
struct Spans {
    founder: Option<Range<usize>>,
    max_participants: Option<Range<usize>>,
    roles_key: Option<Range<usize>>,
    role: BTreeMap<RoleName, Range<usize>>,
    max_instances: BTreeMap<RoleName, Range<usize>>,
    entry: BTreeMap<(RoleName, Route, RoleName), Range<usize>>,
    /// Route entries of roles whose own name is not valid: `domain` never sees them, so
    /// their targets are checked here.
    orphans: Vec<(String, Route, RoleName, Option<Range<usize>>)>,
}

struct Reader<'t> {
    text: &'t str,
    findings: Vec<(usize, Finding)>,
    spans: Spans,
    /// Entry spans of the role being read when its name is not valid.
    last_entry_span: BTreeMap<(Route, RoleName), Option<Range<usize>>>,
}

impl<'t> Reader<'t> {
    fn new(text: &'t str) -> Self {
        Self {
            text,
            findings: Vec::new(),
            spans: Spans::default(),
            last_entry_span: BTreeMap::new(),
        }
    }

    fn read(mut self) -> Result<Score, Vec<Finding>> {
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
        let founder = self.founder(top);
        let max_participants = self.limits(top);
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
        match Score::new(founder, max_participants, roles) {
            Ok(score) if self.findings.is_empty() => return Ok(score),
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
            if WORK_RULE_KEYS.contains(&name) {
                self.find(
                    span,
                    format!(
                        "`{name}` declares work rules, which come in Phase 2; this Descant runs \
                         conversation-only teams, so remove it"
                    ),
                    Vec::new(),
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

    fn limits(&mut self, top: &dyn TableLike) -> u32 {
        let Some(item) = top.get("limits") else {
            return DEFAULT_MAX_PARTICIPANTS;
        };
        let Some(limits) = item.as_table_like() else {
            self.find(item.span(), "`limits` is a table".into(), Vec::new());
            return DEFAULT_MAX_PARTICIPANTS;
        };
        self.unknown_keys(limits, LIMIT_KEYS, "`limits`");
        match limits.get("max_participants") {
            None => DEFAULT_MAX_PARTICIPANTS,
            Some(item) => {
                self.spans.max_participants = item.span();
                self.count(item, "`max_participants`")
                    .unwrap_or(DEFAULT_MAX_PARTICIPANTS)
            }
        }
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
        if let Some(item) = table.get("isolation") {
            match item.as_str() {
                Some("none") => role.isolation = Isolation::None,
                Some(level @ ("worktree" | "sandbox")) => self.find(
                    item.span(),
                    format!("isolation `{level}` comes in a later phase; Phase 1 has `none`"),
                    strings(&["none"]),
                ),
                _ => self.find(
                    item.span(),
                    format!("unknown `isolation` for role `{label}`"),
                    strings(&["none"]),
                ),
            }
        }
        role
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
        };
        self.find(span, message, alternatives);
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

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}
