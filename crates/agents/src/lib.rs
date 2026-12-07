//! One module per coding agent: worker launch arguments, stream codecs and turn-event mapping
//! (FEAT-002 design, "Workers" and "The turn proof"), and the Human's choice of agent and model
//! for each role ([`config`]).
//!
//! Each agent module is the trusted boundary of the turn proof: what it reads from the agent's
//! stream becomes the [`descant_domain::turn::ReportedEnd`] that settles a turn. Its mapping is
//! tested against transcripts recorded from the real agent, kept in `tests/transcripts/`.

use std::fmt;

use descant_domain::ids::{MailId, ParticipantId};
use descant_domain::mail::Body;
use descant_domain::score::RoleName;

pub mod claude_code;
pub mod config;

/// A coding agent Descant runs as a worker. Codex and pi come with their own work packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    ClaudeCode,
}

impl Agent {
    /// Every agent, in the order they are listed to the Human.
    pub const ALL: [Self; 1] = [Self::ClaudeCode];

    /// The agent's name in `config.toml` and in `health`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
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
}

/// A batch as one text: a line saying what it is, then the mails as a JSON array, each with
/// its id, sender and text, and whether it is given again. A mail's text is a JSON string in
/// it, so no text can pass for another mail or another sender.
#[must_use]
pub fn batch_text(mails: &[Delivery<'_>]) -> String {
    let mails: Vec<serde_json::Value> = mails
        .iter()
        .map(|mail| {
            serde_json::json!({
                "mail": mail.mail.get(),
                "from": mail.from.get(),
                "from_role": mail.from_role.as_str(),
                "given_again": mail.redelivered,
                "text": mail.body.as_str(),
            })
        })
        .collect();
    let list = serde_json::to_string_pretty(&mails).unwrap_or_default();
    format!(
        "Mail from your team in Descant, as JSON: each mail's id, the participant id and role \
         of its sender, whether it is given again after a turn that did not complete, and its \
         text.\n{list}\n"
    )
}
