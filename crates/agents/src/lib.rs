//! One module per coding agent: worker launch arguments, stream codecs and turn-event mapping
//! (FEAT-002 design, "Workers" and "The turn proof"), and the Human's choice of agent and model
//! for each role ([`config`]).
//!
//! Each agent module is the trusted boundary of the turn proof: what it reads from the agent's
//! stream becomes the [`descant_domain::turn::ReportedEnd`] that settles a turn. Its mapping is
//! tested against transcripts recorded from the real agent, kept in `tests/transcripts/`.

use std::fmt;

use descant_domain::ids::{MailId, ParticipantId};
use descant_domain::mail::{Body, Label};
use descant_domain::score::RoleName;

pub mod claude_code;
pub mod codex;
pub mod config;
pub mod hooks;
pub mod pi;

/// A coding agent Descant runs as a worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    ClaudeCode,
    Codex,
    Pi,
}

impl Agent {
    /// Every agent, in the order they are listed to the Human.
    pub const ALL: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::Pi];

    /// The agent's name in `config.toml` and in `health`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Pi => "pi",
        }
    }

    /// The agent named `name`, if Descant runs it.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|agent| agent.name() == name)
    }
}

impl fmt::Display for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// How an agent's version stands with this Descant (REQ-041).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Among the versions this Descant was tested with.
    Tested,
    /// Not among them, and not known to break: a worker starts, with a warning.
    Untested,
    /// Known to break Descant, for the reason given: no worker starts.
    Breaking(&'static str),
}

/// Whether `word` reads as a version number, such as `2.1.337` or `0.163.0-alpha.1`.
fn is_version(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
        && word.contains('.')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '+')
}

/// How `version` stands among an agent's `tested` versions and those `breaking` lists.
fn standing(version: &str, tested: &[&str], breaking: &[(&str, &'static str)]) -> Standing {
    if let Some((_, reason)) = breaking.iter().find(|(listed, _)| *listed == version) {
        Standing::Breaking(reason)
    } else if tested.contains(&version) {
        Standing::Tested
    } else {
        Standing::Untested
    }
}

/// How a worker reaches Descant's tools: `<program> mcp --credential-file <credential_file>
/// --tools <tools>`, with `DESCANT_STATE_DIR` set to `state_dir`, as a stdio MCP server
/// (FEAT-002 design, "Agent tools"). The file holds the credential; the arguments hold only its
/// path.
#[derive(Debug, Clone, Copy)]
pub struct DescantTools<'a> {
    /// The `descant` binary.
    pub program: &'a str,
    /// The worker's credential file.
    pub credential_file: &'a str,
    /// The state directory of the daemon that started the worker.
    pub state_dir: &'a str,
    /// The tools the worker lists, their names joined by commas: chosen by the daemon at its
    /// launch from its role (FEAT-004 design, "Tools and commands").
    pub tools: &'a str,
}

impl DescantTools<'_> {
    /// The arguments of `descant` that serve these tools.
    #[must_use]
    pub fn server_args(&self) -> [&str; 5] {
        [
            "mcp",
            "--credential-file",
            self.credential_file,
            "--tools",
            self.tools,
        ]
    }
}

/// How to start a worker's process. The caller sets its working directory, its environment and
/// where its error output goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
}

/// One mail of a batch, as the worker is given it.
#[derive(Debug, Clone, Copy)]
pub struct Delivery<'a> {
    pub mail: MailId,
    pub from: ParticipantId,
    pub from_role: &'a RoleName,
    /// Offered before in a turn that did not complete.
    pub redelivered: bool,
    pub body: &'a Body,
    /// Its kind and the mail it answers, each left out of the batch when unset.
    pub label: Label,
}

/// A batch as one text: a line saying what it is, then the mails as a JSON array, each with
/// its id, sender and text, whether it is given again, and its kind and the mail it answers
/// when it has them. A mail's text is a JSON string in it, so no text can pass for another
/// mail or another sender.
#[must_use]
pub fn batch_text(mails: &[Delivery<'_>]) -> String {
    let mails: Vec<serde_json::Value> = mails
        .iter()
        .map(|mail| {
            let mut entry = serde_json::Map::new();
            entry.insert("mail".into(), mail.mail.get().into());
            entry.insert("from".into(), mail.from.get().into());
            entry.insert("from_role".into(), mail.from_role.as_str().into());
            if let Some(kind) = mail.label.kind {
                entry.insert("kind".into(), kind.name().into());
            }
            if let Some(reply_to) = mail.label.reply_to {
                entry.insert("reply_to".into(), reply_to.get().into());
            }
            entry.insert("given_again".into(), mail.redelivered.into());
            entry.insert("text".into(), mail.body.as_str().into());
            serde_json::Value::Object(entry)
        })
        .collect();
    let list = serde_json::to_string_pretty(&mails).unwrap_or_default();
    format!(
        "Mail from your team in Descant, as JSON: each mail's id, the participant id and role \
         of its sender, its kind and the id of the mail it answers when it has them, whether it \
         is given again after a turn that did not complete, and its text. A mail of kind alert \
         is written by Descant about the worker named as its sender, not by that worker.\n{list}\n"
    )
}
