//! The mail lifecycle (FEAT-002 design, "Mail lifecycle").
//!
//! ```text
//! recorded --offer(batch, turn)--> offered --turn completed--> acknowledged
//!    ^                                 |
//!    +---- turn ended unfinished ------+   (redelivered = true)
//! ```
//!
//! A mail changes state only by a [`Transition`] that a method of [`Mail`] returns. The store
//! writes mail state from transitions alone. `Transition`'s field is private, so no other crate
//! can make one, and the acknowledged kind comes only from [`Mail::acknowledge`], which needs a
//! [`CompletedTurn`]. Together: nothing outside `domain` can persist an acknowledged mail
//! without the proof that its turn completed (proposed invariant 1).
//!
//! A `Mail` can be restored from the store with any content, so every transition also names the
//! state it replaces ([`Transition::previous_state`]), and the store applies it only if the
//! mail's row still holds that state (compare-and-set). A mail restored as offered when its row
//! says otherwise produces a transition the store refuses.

use crate::ids::{MailId, ParticipantId, TurnId};
use crate::turn::{CompletedTurn, OpenTurn, UnfinishedTurn};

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
///
/// Restored from the store as a plain value. Changing it means asking one of its methods for a
/// [`Transition`] and writing that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    id: MailId,
    recipient: ParticipantId,
    state: MailState,
    redelivered: bool,
}

/// A change to one mail, for the store to write.
///
/// Its one field is a private struct, so code outside `domain` can read a transition through
/// the accessors but cannot build one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition(Change);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    previous: Option<MailState>,
    mail: MailId,
    recipient: ParticipantId,
    state: MailState,
    redelivered: bool,
}

/// Why a mail could not change state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailError {
    /// Only a recorded mail can be offered; this one is in another state.
    NotRecorded(MailState),
    /// The turn belongs to another participant than the mail's recipient.
    NotTheRecipient,
    /// The mail was not offered in this turn.
    NotOfferedInThisTurn(MailState),
}

impl Mail {
    /// A new mail to `recipient`, with the id the store gave it.
    #[must_use]
    pub fn record(id: MailId, recipient: ParticipantId) -> (Self, Transition) {
        let mail = Self {
            id,
            recipient,
            state: MailState::Recorded,
            redelivered: false,
        };
        let transition = Transition(Change {
            previous: None,
            mail: id,
            recipient,
            state: MailState::Recorded,
            redelivered: false,
        });
        (mail, transition)
    }

    /// Rebuilds a mail from the store.
    #[must_use]
    pub fn restore(
        id: MailId,
        recipient: ParticipantId,
        state: MailState,
        redelivered: bool,
    ) -> Self {
        Self {
            id,
            recipient,
            state,
            redelivered,
        }
    }

    /// This mail's id.
    #[must_use]
    pub fn id(&self) -> MailId {
        self.id
    }

    /// Who the mail is for.
    #[must_use]
    pub fn recipient(&self) -> ParticipantId {
        self.recipient
    }

    /// Where it is in its lifecycle.
    #[must_use]
    pub fn state(&self) -> MailState {
        self.state
    }

    /// Whether it has been offered before in a turn that ended unfinished.
    #[must_use]
    pub fn redelivered(&self) -> bool {
        self.redelivered
    }

    /// Offers the mail in `turn`, as part of that turn's batch.
    ///
    /// # Errors
    ///
    /// [`MailError::NotRecorded`] unless the mail is recorded; [`MailError::NotTheRecipient`]
    /// unless the turn is its recipient's.
    pub fn offer(&self, turn: &OpenTurn) -> Result<Transition, MailError> {
        match self.state {
            MailState::Recorded => {}
            MailState::Offered(_) | MailState::Acknowledged(_) => {
                return Err(MailError::NotRecorded(self.state));
            }
        }
        if turn.participant() != self.recipient {
            return Err(MailError::NotTheRecipient);
        }
        Ok(self.to(MailState::Offered(turn.id()), self.redelivered))
    }

    /// Acknowledges the mail: the only way to the acknowledged state.
    ///
    /// # Errors
    ///
    /// [`MailError::NotOfferedInThisTurn`] unless the mail was offered in the completed turn.
    pub fn acknowledge(&self, completed: &CompletedTurn) -> Result<Transition, MailError> {
        self.offered_in(completed.id())?;
        Ok(self.to(MailState::Acknowledged(completed.id()), self.redelivered))
    }

    /// Returns the mail to pending after its turn ended unfinished, marked redelivered.
    ///
    /// # Errors
    ///
    /// [`MailError::NotOfferedInThisTurn`] unless the mail was offered in that turn.
    pub fn return_to_pending(&self, unfinished: &UnfinishedTurn) -> Result<Transition, MailError> {
        self.offered_in(unfinished.id())?;
        Ok(self.to(MailState::Recorded, true))
    }

    fn offered_in(&self, turn: TurnId) -> Result<(), MailError> {
        match self.state {
            MailState::Offered(offered) if offered == turn => Ok(()),
            MailState::Offered(_) | MailState::Recorded | MailState::Acknowledged(_) => {
                Err(MailError::NotOfferedInThisTurn(self.state))
            }
        }
    }

    fn to(&self, state: MailState, redelivered: bool) -> Transition {
        Transition(Change {
            previous: Some(self.state),
            mail: self.id,
            recipient: self.recipient,
            state,
            redelivered,
        })
    }
}

impl Transition {
    /// The mail the change applies to.
    #[must_use]
    pub fn mail_id(&self) -> MailId {
        self.0.mail
    }

    /// The mail's recipient.
    #[must_use]
    pub fn recipient(&self) -> ParticipantId {
        self.0.recipient
    }

    /// The state the mail's row must hold for the change to apply; `None` when the change
    /// records a new mail and no row may exist yet. The store refuses the change otherwise.
    #[must_use]
    pub fn previous_state(&self) -> Option<MailState> {
        self.0.previous
    }

    /// The state the mail moves to.
    #[must_use]
    pub fn new_state(&self) -> MailState {
        self.0.state
    }

    /// The turn of the new state, if it has one.
    #[must_use]
    pub fn turn_id(&self) -> Option<TurnId> {
        match self.0.state {
            MailState::Recorded => None,
            MailState::Offered(turn) | MailState::Acknowledged(turn) => Some(turn),
        }
    }

    /// Whether the mail is marked redelivered after the change.
    #[must_use]
    pub fn redelivered(&self) -> bool {
        self.0.redelivered
    }

    /// The mail as it is after the change, for the caller to keep working with.
    #[must_use]
    pub fn applied(&self) -> Mail {
        Mail::restore(
            self.0.mail,
            self.0.recipient,
            self.0.state,
            self.0.redelivered,
        )
    }
}
