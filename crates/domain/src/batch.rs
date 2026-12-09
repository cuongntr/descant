//! What the store writes after a mail is recorded: a [`Batch`] of changes that `domain` decided
//! together.
//!
//! Every change to existing mail or turns leaves `domain` inside a batch: opening a turn with
//! the mail offered in it, binding the agent's turn id, and settling a turn with the mail it
//! carried. A new mail is not a change: its first row is [`MailRow::recorded`], which the store
//! writes with the mail's sender and text. The store applies a batch in **one transaction, all or nothing**, and applies
//! each change only if the row still holds exactly the values the change names as its previous
//! ones (compare-and-set). Values restored from the store can carry any content, so this is what
//! stops a wrongly restored mail or turn from changing anything.
//!
//! No code outside `domain` can build a batch or any change in it: their fields are private.

use crate::ids::{AgentTurnId, MailId, ParticipantId, SessionId, TurnId};
use crate::mail::MailState;
use crate::turn::UnfinishedReason;

/// Why the store refused a batch. The store applies a batch only if none of these holds; a
/// refused batch changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The turn's row is not what the change names as previous, or not of that participant and
    /// session.
    TurnRow(TurnId),
    /// The mail's row is not exactly what the change names as previous.
    MailRow(MailId),
    /// A turn was to be opened, for no session, for a participant that is not a worker.
    NotAWorker(ParticipantId),
    /// A turn was to be opened for a session that does not attend the participant.
    NotAttended(ParticipantId),
    /// A turn was to be opened while this mail to its worker would stay recorded.
    PendingLeftBehind(MailId),
    /// The participant would have two open turns.
    SecondOpenTurn(ParticipantId),
    /// This mail would stay offered in a turn that is not open.
    MailLeftOffered(MailId),
    /// A change of attendance would leave this turn open for a session that no longer attends
    /// its participant.
    OpenTurnLeft(TurnId),
    /// A batch given with a change of attendance does not end its turn unfinished because the
    /// session left (`None`: it changes no turn), so it could not be the end of a turn that
    /// change leaves behind.
    NotLeftBehind(Option<TurnId>),
}

/// Changes to apply together, all or none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    turn: Option<TurnChange>,
    mails: Vec<MailChange>,
}

/// A change to one turn's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnChange {
    turn: TurnId,
    participant: ParticipantId,
    session: Option<SessionId>,
    previous: Option<TurnRow>,
    next: TurnRow,
}

/// A turn's row as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnRow {
    /// The turn is open, bound to this agent identifier or to none.
    Open(Option<AgentTurnId>),
    /// The turn completed. Final.
    Completed,
    /// The turn ended without completing. Final.
    Unfinished(UnfinishedReason),
}

/// A change to one mail's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailChange {
    mail: MailId,
    previous: MailRow,
    next: MailRow,
}

/// A mail's row as the store holds it (sender and body aside, which never change).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MailRow {
    /// Who the mail is for.
    pub recipient: ParticipantId,
    /// Where it is in its lifecycle.
    pub state: MailState,
    /// Whether it was offered before in a turn that ended unfinished.
    pub redelivered: bool,
}

impl MailRow {
    /// The first row of a new mail to `recipient`: recorded, never offered.
    #[must_use]
    pub const fn recorded(recipient: ParticipantId) -> Self {
        Self {
            recipient,
            state: MailState::Recorded,
            redelivered: false,
        }
    }
}

impl Batch {
    pub(crate) fn new(turn: Option<TurnChange>, mails: Vec<MailChange>) -> Self {
        Self { turn, mails }
    }

    /// The change to a turn, if the batch has one.
    #[must_use]
    pub fn turn(&self) -> Option<&TurnChange> {
        self.turn.as_ref()
    }

    /// The changes to mail, in no particular order.
    #[must_use]
    pub fn mails(&self) -> &[MailChange] {
        &self.mails
    }
}

impl TurnChange {
    pub(crate) fn new(
        turn: TurnId,
        participant: ParticipantId,
        session: Option<SessionId>,
        previous: Option<TurnRow>,
        next: TurnRow,
    ) -> Self {
        Self {
            turn,
            participant,
            session,
            previous,
            next,
        }
    }

    /// The turn.
    #[must_use]
    pub fn turn(&self) -> TurnId {
        self.turn
    }

    /// The participant whose turn it is: a worker, or the Human's participant.
    #[must_use]
    pub fn participant(&self) -> ParticipantId {
        self.participant
    }

    /// The session the turn was opened for; `None` for a worker's turn.
    #[must_use]
    pub fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// What the row must hold for the change to apply; `None` when the change opens the turn
    /// and no row may exist yet.
    #[must_use]
    pub fn previous(&self) -> Option<&TurnRow> {
        self.previous.as_ref()
    }

    /// What the row holds afterwards.
    #[must_use]
    pub fn next(&self) -> &TurnRow {
        &self.next
    }
}

impl MailChange {
    pub(crate) fn new(mail: MailId, previous: MailRow, next: MailRow) -> Self {
        Self {
            mail,
            previous,
            next,
        }
    }

    /// The mail.
    #[must_use]
    pub fn mail(&self) -> MailId {
        self.mail
    }

    /// What the row must hold for the change to apply.
    #[must_use]
    pub fn previous(&self) -> MailRow {
        self.previous
    }

    /// What the row holds afterwards.
    #[must_use]
    pub fn next(&self) -> MailRow {
        self.next
    }
}
