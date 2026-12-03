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
//! in a [`Batch`] together with the turn change that justifies it. The acknowledged state is
//! reached only through a [`crate::turn::CompletedTurn`] (proposed invariant 1).

use crate::batch::{Batch, MailChange, MailRow};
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
    /// A new mail to `recipient`, with the id the store gave it, and the batch that records it.
    #[must_use]
    pub fn record(id: MailId, recipient: ParticipantId) -> (Self, Batch) {
        let row = MailRow {
            recipient,
            state: MailState::Recorded,
            redelivered: false,
        };
        let batch = Batch::new(None, vec![MailChange::new(id, None, row)]);
        (Self { id, row }, batch)
    }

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
        MailChange::new(self.id, Some(self.row), next)
    }
}
