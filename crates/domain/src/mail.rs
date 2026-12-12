//! The mail lifecycle (FEAT-002 design, "Mail lifecycle").
//!
//! ```text
//! recorded --offer(batch, turn)--> offered --turn completed--> acknowledged
//!    ^                                 |
//!    +---- turn ended unfinished ------+   (redelivered = true)
//! ```
//!
//! A [`Mail`] is a plain value restored from the store. It cannot change itself: offering,
//! acknowledging and returning mail happen only through [`crate::turn`], which puts each change
//! in a [`crate::batch::Batch`] together with the turn change that justifies it. The acknowledged state is
//! reached only through a [`crate::turn::CompletedTurn`] (proposed invariant 1).

use crate::batch::{MailChange, MailRow};
use crate::ids::{MailId, ParticipantId, TurnId};

/// Where a mail is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailState {
    /// Waiting to be offered to its recipient.
    Recorded,
    /// Offered to its recipient in a turn that has not ended.
    Offered(TurnId),
    /// The recipient's turn on it completed. Final.
    Acknowledged(TurnId),
}

/// A mail as `domain` sees it: identity, recipient and lifecycle. Sender and body live in the
/// store; no rule here depends on them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    id: MailId,
    row: MailRow,
}

/// A mail's text. Its `Debug` output shows only its length and it has no `Display`, so it
/// cannot be formatted into a log line (FEAT-002 design, "Security").
#[derive(Clone, PartialEq, Eq)]
pub struct Body(String);

impl Body {
    /// Wraps the text a participant sent.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The text, for storing and for delivery.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Body({} bytes)", self.0.len())
    }
}

/// What a mail is, as its sender labelled it (FEAT-004 design, "Mail kinds and replies").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MailKind {
    /// Work given to the recipient.
    Task,
    /// Work handed back.
    Handback,
    /// Work sent back to be done again.
    Rework,
    /// A question.
    Ask,
    /// Anything else.
    Note,
    /// Descant's own report, such as a held worker's; no participant sends it.
    Alert,
}

impl MailKind {
    /// Every kind, in the design's order.
    pub const ALL: [Self; 6] = [
        Self::Task,
        Self::Handback,
        Self::Rework,
        Self::Ask,
        Self::Note,
        Self::Alert,
    ];

    /// The kind's name, as `send` takes it and the store keeps it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Handback => "handback",
            Self::Rework => "rework",
            Self::Ask => "ask",
            Self::Note => "note",
            Self::Alert => "alert",
        }
    }

    /// The kind `name` names.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// Whether a participant may give its own mail this kind through `send`. `alert` is
    /// Descant's alone; in a team with work rules, `task`, `handback` and `rework` come only
    /// from work transitions, as their notices (CHG-001, decision 3).
    #[must_use]
    pub fn sendable(self, work_rules: bool) -> bool {
        match self {
            Self::Alert => false,
            Self::Task | Self::Handback | Self::Rework => !work_rules,
            Self::Ask | Self::Note => true,
        }
    }
}

impl std::fmt::Display for MailKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// A mail's kind and the mail it replies to, both optional, as stored and shown with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Label {
    pub kind: Option<MailKind>,
    pub reply_to: Option<MailId>,
}

/// Why mail could not change state. The whole batch is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailError {
    /// Only a recorded mail can be offered; this one is in another state.
    NotRecorded(MailId, MailState),
    /// The mail is for another participant than the turn's worker.
    NotTheRecipient(MailId),
    /// The mail was not offered in this turn.
    NotOfferedInThisTurn(MailId, MailState),
}

impl Mail {
    /// Rebuilds a mail from the store.
    #[must_use]
    pub fn restore(id: MailId, row: MailRow) -> Self {
        Self { id, row }
    }

    /// This mail's id.
    #[must_use]
    pub fn id(&self) -> MailId {
        self.id
    }

    /// The row this value was restored from or built as.
    #[must_use]
    pub fn row(&self) -> MailRow {
        self.row
    }

    pub(crate) fn offer(
        &self,
        turn: TurnId,
        worker: ParticipantId,
    ) -> Result<MailChange, MailError> {
        match self.row.state {
            MailState::Recorded => {}
            MailState::Offered(_) | MailState::Acknowledged(_) => {
                return Err(MailError::NotRecorded(self.id, self.row.state));
            }
        }
        if self.row.recipient != worker {
            return Err(MailError::NotTheRecipient(self.id));
        }
        Ok(self.change(MailState::Offered(turn), self.row.redelivered))
    }

    pub(crate) fn acknowledge(&self, turn: TurnId) -> Result<MailChange, MailError> {
        self.offered_in(turn)?;
        Ok(self.change(MailState::Acknowledged(turn), self.row.redelivered))
    }

    pub(crate) fn return_to_pending(&self, turn: TurnId) -> Result<MailChange, MailError> {
        self.offered_in(turn)?;
        Ok(self.change(MailState::Recorded, true))
    }

    fn offered_in(&self, turn: TurnId) -> Result<(), MailError> {
        match self.row.state {
            MailState::Offered(offered) if offered == turn => Ok(()),
            MailState::Offered(_) | MailState::Recorded | MailState::Acknowledged(_) => {
                Err(MailError::NotOfferedInThisTurn(self.id, self.row.state))
            }
        }
    }

    fn change(&self, state: MailState, redelivered: bool) -> MailChange {
        let next = MailRow {
            recipient: self.row.recipient,
            state,
            redelivered,
        };
        MailChange::new(self.id, self.row, next)
    }
}
