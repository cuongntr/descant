//! The Human's `config.toml`: which coding agent and model plays each role (FEAT-002 design,
//! "Scores").
//!
//! ```toml
//! [workers]                 # every role
//! agent = "claude-code"
//! model = "sonnet"
//!
//! [workers.roles.peer]      # the role `peer`, in any team
//! model = "haiku"
//! ```
//!
//! A key left out falls back to `[workers]`, then to Claude Code with the agent's own default
//! model; so does a missing file. Unknown keys and agents are findings, each with its line.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;

use descant_domain::score::RoleName;
use toml_edit::{Document, Item, TableLike};

use crate::Agent;

/// The Human's choices, read from `config.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    every_role: Choice,
    roles: BTreeMap<RoleName, Choice>,
}

/// What one table chooses; `None` is left to the table above.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Choice {
    agent: Option<Agent>,
    model: Option<String>,
}

/// Whether `model` may be passed to an agent as a model name: it becomes one argument of the
/// agent's command, so an empty one, or one that starts with `-` and would be read as an option,
/// is not.
#[must_use]
pub fn is_model_name(model: &str) -> bool {
    !model.is_empty() && !model.starts_with('-')
}

/// The agent and model a worker of one role runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerChoice {
    pub agent: Agent,
    /// `None`: the agent's own default.
    pub model: Option<String>,
}

impl Config {
    /// What a worker of `role` runs.
    #[must_use]
    pub fn worker(&self, role: &RoleName) -> WorkerChoice {
        let own = self.roles.get(role);
        WorkerChoice {
            agent: own
                .and_then(|c| c.agent)
                .or(self.every_role.agent)
                .unwrap_or(Agent::ClaudeCode),
            model: own
                .and_then(|c| c.model.clone())
                .or_else(|| self.every_role.model.clone()),
        }
    }
}

/// One thing wrong with `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Its line, from 1.
    pub line: usize,
    /// What is wrong, in words.
    pub message: String,
    /// What would be valid in its place; empty when there is no list to give.
    pub alternatives: Vec<String>,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)?;
        if !self.alternatives.is_empty() {
            write!(f, " (valid: {})", self.alternatives.join(", "))?;
        }
        Ok(())
    }
}

/// Reads the text of `config.toml`.
///
/// # Errors
///
/// Every finding, in the order of the file.
pub fn parse(text: &str) -> Result<Config, Vec<Finding>> {
    let mut reader = Reader {
        text,
        findings: Vec::new(),
    };
    let config = reader.read();
    if reader.findings.is_empty() {
        Ok(config)
    } else {
        reader.findings.sort_by_key(|f| f.line);
        Err(reader.findings)
    }
}

struct Reader<'t> {
    text: &'t str,
    findings: Vec<Finding>,
}

impl Reader<'_> {
    fn read(&mut self) -> Config {
        let document = match Document::parse(self.text) {
            Ok(document) => document,
            Err(e) => {
                let message = format!("not valid TOML: {}", e.message().trim_end());
                self.find(e.span(), message, &[]);
                return Config::default();
            }
        };
        let top = document.as_table();
        self.unknown_keys(top, &["workers"], "the file");
        let Some(workers) = self.table(top.get("workers"), "`workers`") else {
            return Config::default();
        };
        self.unknown_keys(workers, &["agent", "model", "roles"], "`workers`");
        let every_role = self.choice(workers);
        let mut roles = BTreeMap::new();
        if let Some(table) = self.table(workers.get("roles"), "`workers.roles`") {
            for (name, item) in table.iter() {
                let span = table.get_key_value(name).and_then(|(key, _)| key.span());
                let Some(role) = RoleName::new(name) else {
                    let message = format!(
                        "`{name}` is not a role name: lowercase letters, digits and `-`, \
                         starting with a letter"
                    );
                    self.find(span, message, &[]);
                    continue;
                };
                let within = format!("`workers.roles.{name}`");
                if let Some(table) = self.table(Some(item), &within) {
                    self.unknown_keys(table, &["agent", "model"], &within);
                    roles.insert(role, self.choice(table));
                }
            }
        }
        Config { every_role, roles }
    }

    fn choice(&mut self, table: &dyn TableLike) -> Choice {
        let agent = table.get("agent").and_then(|item| {
            let name = self.text_of(item, "`agent`")?;
            let agent = Agent::from_name(name);
            if agent.is_none() {
                let names: Vec<&str> = Agent::ALL.iter().map(|a| a.name()).collect();
                let message = format!("Descant does not run the agent `{name}`");
                self.find(item.span(), message, &names);
            }
            agent
        });
        let model = table.get("model").and_then(|item| {
            let model = self.text_of(item, "`model`")?;
            if !is_model_name(model) {
                let message = format!("`{model}` is not a model name");
                self.find(item.span(), message, &[]);
                return None;
            }
            Some(model.to_owned())
        });
        Choice { agent, model }
    }

    fn table<'i>(&mut self, item: Option<&'i Item>, what: &str) -> Option<&'i dyn TableLike> {
        let item = item?;
        let table = item.as_table_like();
        if table.is_none() {
            self.find(item.span(), format!("{what} is a table"), &[]);
        }
        table
    }

    fn text_of<'i>(&mut self, item: &'i Item, what: &str) -> Option<&'i str> {
        let text = item.as_str();
        if text.is_none() {
            self.find(item.span(), format!("{what} is text, in quotes"), &[]);
        }
        text
    }

    fn unknown_keys(&mut self, table: &dyn TableLike, known: &[&str], within: &str) {
        for (name, _) in table.iter() {
            if !known.contains(&name) {
                let span = table.get_key_value(name).and_then(|(key, _)| key.span());
                self.find(span, format!("unknown key `{name}` in {within}"), known);
            }
        }
    }

    /// Records a finding at `span`, or at the start of the file when there is none.
    fn find(&mut self, span: Option<Range<usize>>, message: String, alternatives: &[&str]) {
        let at = span.map_or(0, |span| span.start).min(self.text.len());
        self.findings.push(Finding {
            line: self.text[..at].matches('\n').count() + 1,
            message,
            alternatives: alternatives.iter().map(|&a| a.to_owned()).collect(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, WorkerChoice, parse};
    use crate::Agent;
    use descant_domain::score::RoleName;

    fn role(name: &str) -> RoleName {
        RoleName::new(name).unwrap()
    }

    #[test]
    fn without_a_file_every_role_runs_claude_code_with_its_default_model() {
        let choice = Config::default().worker(&role("peer"));
        assert_eq!(
            choice,
            WorkerChoice {
                agent: Agent::ClaudeCode,
                model: None
            }
        );
        assert_eq!(parse("").unwrap(), Config::default());
    }

    #[test]
    fn a_role_of_its_own_overrides_every_role_key_by_key() {
        let config = parse(
            "[workers]\nagent = \"claude-code\"\nmodel = \"sonnet\"\n\n\
             [workers.roles.peer]\nmodel = \"haiku\"\n",
        )
        .unwrap();
        assert_eq!(config.worker(&role("peer")).model.as_deref(), Some("haiku"));
        assert_eq!(
            config.worker(&role("lead")).model.as_deref(),
            Some("sonnet")
        );
        assert_eq!(config.worker(&role("peer")).agent, Agent::ClaudeCode);
    }

    #[test]
    fn a_role_may_name_codex() {
        let config =
            parse("[workers.roles.reviewer]\nagent = \"codex\"\nmodel = \"gpt-6-luna\"\n").unwrap();
        assert_eq!(
            config.worker(&role("reviewer")),
            WorkerChoice {
                agent: Agent::Codex,
                model: Some("gpt-6-luna".to_owned())
            }
        );
        assert_eq!(config.worker(&role("lead")).agent, Agent::ClaudeCode);
    }

    #[test]
    fn each_mistake_is_a_finding_at_its_line() {
        let text = "colour = 1\n\
                    [workers]\n\
                    agent = \"gemini\"\n\
                    model = \"--dangerously\"\n\
                    [workers.roles.Peer]\n\
                    model = \"haiku\"\n\
                    [workers.roles.lead]\n\
                    modle = \"haiku\"\n\
                    agent = 3\n";
        let findings = parse(text).unwrap_err();
        let shown: Vec<String> = findings.iter().map(ToString::to_string).collect();
        assert_eq!(
            shown,
            [
                "line 1: unknown key `colour` in the file (valid: workers)",
                "line 3: Descant does not run the agent `gemini` (valid: claude-code, codex, pi)",
                "line 4: `--dangerously` is not a model name",
                "line 5: `Peer` is not a role name: lowercase letters, digits and `-`, \
                 starting with a letter",
                "line 8: unknown key `modle` in `workers.roles.lead` (valid: agent, model)",
                "line 9: `agent` is text, in quotes",
            ]
        );
    }

    #[test]
    fn text_that_is_not_toml_is_one_finding() {
        let findings = parse("[workers\n").unwrap_err();
        assert_eq!(findings.len(), 1);
        assert!(
            findings[0].message.starts_with("not valid TOML"),
            "{findings:?}"
        );
    }
}
