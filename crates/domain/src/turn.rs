//! Turns, and the proof that one completed.
//!
//! A [`CompletedTurn`] is the only thing that can acknowledge mail. Its fields are private and
//! nothing outside this crate can build one; the only way to get one is [`OpenTurn::settle`]
//! with a [`ReportedEnd`] that says the turn completed and names that very turn. Using it
//! ([`CompletedTurn::acknowledge`]) consumes it, and yields one [`Batch`] holding the turn's
//! change to completed together with every mail it acknowledges, which the store applies all or
//! nothing (see [`crate::batch`]).
//!
//! An `OpenTurn` is not `Clone`, and settling or abandoning it consumes it, so one value cannot
//! be ended twice. A turn restored from the store with the wrong content produces a batch whose
//! turn change names a previous row the store does not hold, so the store refuses the whole
//! batch, mail included.
//!
//! What the types cannot check is whether a `ReportedEnd` is true; any crate can build one.
//! Turning an agent's raw events into a `ReportedEnd` is each agent module's job, and is tested
//! against recorded transcripts (FEAT-002 design, "The turn proof").

use crate::batch::{Batch, MailChange, TurnChange, TurnRow};
use crate::ids::{AgentTurnId, ParticipantId, SessionId, TurnId};
use crate::mail::{Mail, MailError};

/// A turn that has been opened and has not ended: a worker's, or the Human's participant's
/// for the session attending it, which the turn belongs to (FEAT-003 design, "Turns of an
/// attended session").
///
/// It is restored from the store as a plain value; restoring one grants nothing by itself.
#[derive(Debug, PartialEq, Eq)]
pub struct OpenTurn {
    id: TurnId,
    participant: ParticipantId,
    session: Option<SessionId>,
    agent_turn: Option<AgentTurnId>,
}

/// How the agent said a turn ended. Built by an agent module from the agent's own events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedEnd {
    /// The agent's identifier for the turn, when the agent gives one.
    pub agent_turn: Option<AgentTurnId>,
    /// What the agent reported.
    pub outcome: Outcome,
    /// Why it failed, when the outcome is [`Outcome::Failed`] and the agent said why.
    pub failure: Option<Failure>,
}

/// Why an agent's turn failed, or why it refused to start one (FEAT-004 design, "Failed turns
/// reported upward").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Whether the agent's provider or the network failed it.
    pub class: FailureClass,
    /// The agent's own words.
    pub text: FailureText,
}

/// What failed a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureClass {
    /// The agent's provider or the network, by a signal WP-001 recorded for that agent: the
    /// provider overloaded or unreachable. Two in a row hold the worker.
    Provider,
    /// Anything else, a token limit included. It holds nothing.
    Other,
}

/// The agent's words for a failure, cut to [`FailureText::MAX`] characters. They are the
/// agent's text, carried as mail text is: never shown by `Debug`, never written to a log or to
/// the team's record (INV-006); an alert gives them as a JSON string.
#[derive(Clone, PartialEq, Eq)]
pub struct FailureText(String);

impl FailureText {
    /// The most characters kept.
    pub const MAX: usize = 300;

    /// The agent's words, cut to [`FailureText::MAX`] characters.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(text.chars().take(Self::MAX).collect())
    }

    /// The words.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for FailureText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FailureText({} characters)", self.0.chars().count())
    }
}

impl Failure {
    /// A failure of the agent's provider, in the agent's `text`.
    #[must_use]
    pub fn provider(text: &str) -> Self {
        Self {
            class: FailureClass::Provider,
            text: FailureText::new(text),
        }
    }

    /// Any other failure, in the agent's `text`.
    #[must_use]
    pub fn other(text: &str) -> Self {
        Self {
            class: FailureClass::Other,
            text: FailureText::new(text),
        }
    }

    /// Whether the provider failed.
    #[must_use]
    pub fn is_provider(&self) -> bool {
        self.class == FailureClass::Provider
    }
}

/// How many provider failures since a worker's last completed turn hold it, with `retries`
/// retries since then: the second in a row holds it (CHG-001, decision 4), and each retry
/// starts the count again. An interruption, a stop, a restart or another failure neither counts
/// nor breaks the row.
#[must_use]
pub fn holds(provider_failures: u32, retries: u32) -> bool {
    provider_failures >= HOLD_AFTER.saturating_mul(retries.saturating_add(1))
}

/// The provider failures in a row that hold a worker.
pub const HOLD_AFTER: u32 = 2;

/// The retries without a completed turn after which only the Human may retry (CHG-001,
/// decision 5).
pub const MAX_RETRIES: u32 = 3;

/// The ending an agent reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The agent finished its work on the input.
    Completed,
    /// The turn was interrupted or cancelled.
    Interrupted,
    /// The agent reported that the turn failed.
    Failed,
}

/// Why Descant ended a turn without the agent reporting its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbandonCause {
    /// The worker's process exited.
    ProcessExited,
    /// The turn was open when the daemon started.
    DaemonRestarted,
    /// Writing the batch to the worker's input failed or did not finish in time.
    WriteFailed,
    /// The agent refused to start the turn or gave no turn identifier.
    StartFailed,
    /// The session the turn was opened for stopped attending its participant: it ended, was
    /// replaced by a newer session, or attends another team.
    SessionLeft,
    /// The agent reported the turn of an attended session completed, but the batch's mark is
    /// not in the session's transcript: the agent may never have been given the batch.
    BatchNotSeen,
}

/// Why a turn ended unfinished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnfinishedReason {
    /// The agent reported an end other than completed.
    Reported(Outcome),
    /// Descant ended the turn itself.
    Abandoned(AbandonCause),
    /// The agent reported the turn failed by its provider ([`FailureClass::Provider`]).
    ProviderFailed,
    /// The agent refused to start the turn because of its provider.
    ProviderRefused,
}

impl UnfinishedReason {
    /// Whether the agent's provider ended the turn: what counts towards a hold.
    #[must_use]
    pub fn is_provider(self) -> bool {
        matches!(self, Self::ProviderFailed | Self::ProviderRefused)
    }
}

/// Proof that a turn completed. Only [`OpenTurn::settle`] makes one; using it consumes it.
#[derive(Debug, PartialEq, Eq)]
pub struct CompletedTurn {
    turn: OpenTurn,
}

/// A turn that ended without completing; its mail goes back to pending, marked redelivered.
#[derive(Debug, PartialEq, Eq)]
pub struct UnfinishedTurn {
    turn: OpenTurn,
    reason: UnfinishedReason,
}

/// The result of giving a reported end to an open turn.
#[derive(Debug, PartialEq, Eq)]
pub enum Settlement {
    /// The turn completed.
    Completed(CompletedTurn),
    /// The turn ended without completing.
    Unfinished(UnfinishedTurn),
    /// The end names another turn (late, duplicated or for a turn already ended). It settles
    /// nothing; the turn is handed back, still open. The caller records it in the team's
    /// record.
    Stray(OpenTurn),
}

/// Why a turn could not be opened or bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnError {
    /// The worker already has an open turn; the next batch waits for it to end.
    AlreadyOpen(TurnId),
    /// The turn already carries the agent's identifier.
    AlreadyBound,
    /// A mail could not be offered; nothing was opened.
    Mail(MailError),
}

impl OpenTurn {
    /// Opens a turn for `participant`, a worker, and offers it `pending`: all of the worker's recorded mail,
    /// in one batch. `already_open` is the participant's open turn, if any: a worker has at
    /// most one.
    ///
    /// # Errors
    ///
    /// [`TurnError::AlreadyOpen`] when the participant has an open turn; [`TurnError::Mail`]
    /// when any mail is not recorded or not for this participant.
    pub fn open(
        id: TurnId,
        participant: ParticipantId,
        already_open: Option<&OpenTurn>,
        pending: &[Mail],
    ) -> Result<(Self, Batch), TurnError> {
        Self::open_for(id, participant, None, already_open, pending)
    }

    /// Opens a turn for `participant`, the Human's participant of a team, for `session`, the
    /// session attending it, and offers it `pending`, as [`OpenTurn::open`] does for a worker.
    /// The store refuses the batch unless `session` attends `participant` when it is applied.
    ///
    /// # Errors
    ///
    /// As [`OpenTurn::open`].
    pub fn open_attended(
        id: TurnId,
        participant: ParticipantId,
        session: SessionId,
        already_open: Option<&OpenTurn>,
        pending: &[Mail],
    ) -> Result<(Self, Batch), TurnError> {
        Self::open_for(id, participant, Some(session), already_open, pending)
    }

    fn open_for(
        id: TurnId,
        participant: ParticipantId,
        session: Option<SessionId>,
        already_open: Option<&OpenTurn>,
        pending: &[Mail],
    ) -> Result<(Self, Batch), TurnError> {
        if let Some(open) = already_open {
            return Err(TurnError::AlreadyOpen(open.id));
        }
        let offers = pending
            .iter()
            .map(|mail| mail.offer(id, participant))
            .collect::<Result<Vec<MailChange>, MailError>>()
            .map_err(TurnError::Mail)?;
        let turn = Self {
            id,
            participant,
            session,
            agent_turn: None,
        };
        let change = TurnChange::new(id, participant, session, None, TurnRow::Open(None));
        Ok((turn, Batch::new(Some(change), offers)))
    }

    /// Rebuilds a worker's open turn from the store.
    #[must_use]
    pub fn restore(
        id: TurnId,
        participant: ParticipantId,
        agent_turn: Option<AgentTurnId>,
    ) -> Self {
        Self::restore_for(id, participant, None, agent_turn)
    }

    /// Rebuilds an open turn from the store, with the session it was opened for, if any.
    #[must_use]
    pub fn restore_for(
        id: TurnId,
        participant: ParticipantId,
        session: Option<SessionId>,
        agent_turn: Option<AgentTurnId>,
    ) -> Self {
        Self {
            id,
            participant,
            session,
            agent_turn,
        }
    }

    /// This turn's id.
    #[must_use]
    pub fn id(&self) -> TurnId {
        self.id
    }

    /// The participant the turn belongs to: a worker, or the Human's participant.
    #[must_use]
    pub fn participant(&self) -> ParticipantId {
        self.participant
    }

    /// The session the turn was opened for; `None` for a worker's turn.
    #[must_use]
    pub fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// The agent's identifier for the turn, once bound.
    #[must_use]
    pub fn agent_turn(&self) -> Option<&AgentTurnId> {
        self.agent_turn.as_ref()
    }

    /// Stores the agent's identifier on the turn (Codex's `turn.id`).
    ///
    /// # Errors
    ///
    /// [`TurnError::AlreadyBound`] when the turn already has one.
    pub fn bind(&mut self, agent_turn: AgentTurnId) -> Result<Batch, TurnError> {
        if self.agent_turn.is_some() {
            return Err(TurnError::AlreadyBound);
        }
        let next = TurnRow::Open(Some(agent_turn.clone()));
        let batch = Batch::new(Some(self.change(next)), Vec::new());
        self.agent_turn = Some(agent_turn);
        Ok(batch)
    }

    /// Gives the agent's reported end to this turn.
    ///
    /// The end applies only if it names this turn: the same agent identifier when the turn is
    /// bound, and none when it is not (Claude Code and pi, whose one open turn is the only one
    /// an end can belong to). Anything else is [`Settlement::Stray`].
    #[must_use]
    pub fn settle(self, end: &ReportedEnd) -> Settlement {
        if end.agent_turn != self.agent_turn {
            return Settlement::Stray(self);
        }
        let provider = end.failure.as_ref().is_some_and(Failure::is_provider);
        match end.outcome {
            Outcome::Completed => Settlement::Completed(CompletedTurn { turn: self }),
            Outcome::Failed if provider => Settlement::Unfinished(UnfinishedTurn {
                turn: self,
                reason: UnfinishedReason::ProviderFailed,
            }),
            Outcome::Interrupted | Outcome::Failed => Settlement::Unfinished(UnfinishedTurn {
                turn: self,
                reason: UnfinishedReason::Reported(end.outcome),
            }),
        }
    }

    /// Ends the turn unfinished for a reason Descant observed itself.
    #[must_use]
    pub fn abandon(self, cause: AbandonCause) -> UnfinishedTurn {
        UnfinishedTurn {
            turn: self,
            reason: UnfinishedReason::Abandoned(cause),
        }
    }

    /// Ends the turn unfinished because the agent refused to start it, for `failure` when the
    /// agent said why: [`UnfinishedReason::ProviderRefused`] for its provider, else
    /// [`AbandonCause::StartFailed`].
    #[must_use]
    pub fn refused(self, failure: Option<&Failure>) -> UnfinishedTurn {
        let reason = if failure.is_some_and(Failure::is_provider) {
            UnfinishedReason::ProviderRefused
        } else {
            UnfinishedReason::Abandoned(AbandonCause::StartFailed)
        };
        UnfinishedTurn { turn: self, reason }
    }

    fn change(&self, next: TurnRow) -> TurnChange {
        let previous = Some(TurnRow::Open(self.agent_turn.clone()));
        TurnChange::new(self.id, self.participant, self.session, previous, next)
    }
}

impl CompletedTurn {
    /// The turn that completed.
    #[must_use]
    pub fn id(&self) -> TurnId {
        self.turn.id
    }

    /// Acknowledges `offered`, the mail offered in this turn, in one batch with the turn's
    /// change to completed. Consumes the proof.
    ///
    /// # Errors
    ///
    /// [`MailError::NotOfferedInThisTurn`] when any mail was not offered in this turn; nothing
    /// is acknowledged.
    pub fn acknowledge(self, offered: &[Mail]) -> Result<Batch, MailError> {
        let id = self.turn.id;
        let mails = offered
            .iter()
            .map(|mail| mail.acknowledge(id))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Batch::new(
            Some(self.turn.change(TurnRow::Completed)),
            mails,
        ))
    }
}

impl UnfinishedTurn {
    /// The turn that ended.
    #[must_use]
    pub fn id(&self) -> TurnId {
        self.turn.id
    }

    /// Why it ended unfinished.
    #[must_use]
    pub fn reason(&self) -> UnfinishedReason {
        self.reason
    }

    /// Returns `offered`, the mail offered in this turn, to pending and marked redelivered, in
    /// one batch with the turn's change to unfinished.
    ///
    /// # Errors
    ///
    /// [`MailError::NotOfferedInThisTurn`] when any mail was not offered in this turn; nothing
    /// is returned.
    pub fn return_batch(self, offered: &[Mail]) -> Result<Batch, MailError> {
        let id = self.turn.id;
        let mails = offered
            .iter()
            .map(|mail| mail.return_to_pending(id))
            .collect::<Result<Vec<_>, _>>()?;
        let next = TurnRow::Unfinished(self.reason);
        Ok(Batch::new(Some(self.turn.change(next)), mails))
    }
}
