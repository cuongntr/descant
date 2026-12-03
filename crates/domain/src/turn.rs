//! Turns, and the proof that one completed.
//!
//! A [`CompletedTurn`] is the only thing that can acknowledge mail (see [`crate::mail`]). Its
//! fields are private and its constructor is `pub(crate)`, so outside this crate the only way to
//! get one is [`OpenTurn::settle`] with a [`ReportedEnd`] that says the turn completed and names
//! that very turn. Rust checks this at compile time: code in another crate that writes
//! `CompletedTurn { .. }` does not build.
//!
//! An `OpenTurn` is not `Clone`, and settling or abandoning it consumes it, so one value
//! cannot be ended twice. It can still be restored from the store with any content, so every
//! [`TurnTransition`] names the state it expects to replace, and the store applies it only if
//! the turn's row still holds that state (compare-and-set). A turn restored wrongly therefore
//! produces a transition the store refuses.
//!
//! What the types cannot check is whether a `ReportedEnd` is true; any crate can build one.
//! Turning an agent's raw events into a `ReportedEnd` is each agent module's job, and is tested
//! against recorded transcripts (FEAT-002 design, "The turn proof").

use crate::ids::{AgentTurnId, ParticipantId, TurnId};

/// A turn that has been opened for a worker and has not ended.
///
/// It is restored from the store as a plain value; restoring one grants nothing by itself.
#[derive(Debug, PartialEq, Eq)]
pub struct OpenTurn {
    id: TurnId,
    participant: ParticipantId,
    agent_turn: Option<AgentTurnId>,
}

/// How the agent said a turn ended. Built by an agent module from the agent's own events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedEnd {
    /// The agent's identifier for the turn, when the agent gives one.
    pub agent_turn: Option<AgentTurnId>,
    /// What the agent reported.
    pub outcome: Outcome,
}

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
}

/// Why a turn ended unfinished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnfinishedReason {
    /// The agent reported an end other than completed.
    Reported(Outcome),
    /// Descant ended the turn itself.
    Abandoned(AbandonCause),
}

/// Proof that a turn completed. Only [`OpenTurn::settle`] makes one.
#[derive(Debug, PartialEq, Eq)]
pub struct CompletedTurn {
    id: TurnId,
    participant: ParticipantId,
}

/// A turn that ended without completing: its batch goes back to pending, marked redelivered.
#[derive(Debug, PartialEq, Eq)]
pub struct UnfinishedTurn {
    id: TurnId,
    participant: ParticipantId,
    reason: UnfinishedReason,
}

/// The result of giving a reported end to an open turn.
#[derive(Debug, PartialEq, Eq)]
pub enum Settlement {
    /// The turn completed.
    Completed(CompletedTurn, TurnTransition),
    /// The turn ended without completing.
    Unfinished(UnfinishedTurn, TurnTransition),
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
}

/// A change to a turn for the store to write. Like [`crate::mail::Transition`], it can only be
/// made inside `domain`, and is read through its accessors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnTransition {
    turn: TurnId,
    participant: ParticipantId,
    expected: Expected,
    change: TurnChange,
}

/// The state of a turn's row that a [`TurnTransition`] replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expected {
    /// No row for this turn exists yet.
    Absent,
    /// The turn is open, bound to this agent identifier or to none.
    Open(Option<AgentTurnId>),
}

/// The change a [`TurnTransition`] makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnChange {
    /// The turn was opened, with no agent identifier yet.
    Opened,
    /// The agent's identifier was stored on the turn.
    Bound(AgentTurnId),
    /// The turn completed.
    Completed,
    /// The turn ended without completing.
    Unfinished(UnfinishedReason),
}

impl OpenTurn {
    /// Opens a turn for `participant`. `already_open` is the participant's open turn, if any:
    /// a worker has at most one.
    ///
    /// # Errors
    ///
    /// [`TurnError::AlreadyOpen`] when the participant has an open turn.
    pub fn open(
        id: TurnId,
        participant: ParticipantId,
        already_open: Option<&OpenTurn>,
    ) -> Result<(Self, TurnTransition), TurnError> {
        if let Some(open) = already_open {
            return Err(TurnError::AlreadyOpen(open.id));
        }
        let turn = Self {
            id,
            participant,
            agent_turn: None,
        };
        let transition = TurnTransition {
            turn: id,
            participant,
            expected: Expected::Absent,
            change: TurnChange::Opened,
        };
        Ok((turn, transition))
    }

    /// Rebuilds an open turn from the store.
    #[must_use]
    pub fn restore(
        id: TurnId,
        participant: ParticipantId,
        agent_turn: Option<AgentTurnId>,
    ) -> Self {
        Self {
            id,
            participant,
            agent_turn,
        }
    }

    /// This turn's id.
    #[must_use]
    pub fn id(&self) -> TurnId {
        self.id
    }

    /// The worker the turn belongs to.
    #[must_use]
    pub fn participant(&self) -> ParticipantId {
        self.participant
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
    pub fn bind(&mut self, agent_turn: AgentTurnId) -> Result<TurnTransition, TurnError> {
        if self.agent_turn.is_some() {
            return Err(TurnError::AlreadyBound);
        }
        let transition = self.transition(TurnChange::Bound(agent_turn.clone()));
        self.agent_turn = Some(agent_turn);
        Ok(transition)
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
        match end.outcome {
            Outcome::Completed => Settlement::Completed(
                CompletedTurn {
                    id: self.id,
                    participant: self.participant,
                },
                self.transition(TurnChange::Completed),
            ),
            Outcome::Interrupted | Outcome::Failed => {
                self.unfinished(UnfinishedReason::Reported(end.outcome))
            }
        }
    }

    /// Ends the turn unfinished for a reason Descant observed itself.
    #[must_use]
    pub fn abandon(self, cause: AbandonCause) -> (UnfinishedTurn, TurnTransition) {
        match self.unfinished(UnfinishedReason::Abandoned(cause)) {
            Settlement::Unfinished(turn, transition) => (turn, transition),
            Settlement::Completed(..) | Settlement::Stray(_) => {
                unreachable!("unfinished() returns Settlement::Unfinished")
            }
        }
    }

    fn unfinished(&self, reason: UnfinishedReason) -> Settlement {
        Settlement::Unfinished(
            UnfinishedTurn {
                id: self.id,
                participant: self.participant,
                reason,
            },
            self.transition(TurnChange::Unfinished(reason)),
        )
    }

    fn transition(&self, change: TurnChange) -> TurnTransition {
        TurnTransition {
            turn: self.id,
            participant: self.participant,
            expected: Expected::Open(self.agent_turn.clone()),
            change,
        }
    }
}

impl CompletedTurn {
    /// The turn that completed.
    #[must_use]
    pub fn id(&self) -> TurnId {
        self.id
    }

    /// The worker whose turn it was.
    #[must_use]
    pub fn participant(&self) -> ParticipantId {
        self.participant
    }
}

impl UnfinishedTurn {
    /// The turn that ended.
    #[must_use]
    pub fn id(&self) -> TurnId {
        self.id
    }

    /// The worker whose turn it was.
    #[must_use]
    pub fn participant(&self) -> ParticipantId {
        self.participant
    }

    /// Why it ended unfinished.
    #[must_use]
    pub fn reason(&self) -> UnfinishedReason {
        self.reason
    }
}

impl TurnTransition {
    /// The turn the change applies to.
    #[must_use]
    pub fn turn(&self) -> TurnId {
        self.turn
    }

    /// The worker whose turn it is.
    #[must_use]
    pub fn participant(&self) -> ParticipantId {
        self.participant
    }

    /// The state the turn's row must hold for the change to apply. The store applies the
    /// change only if it does, and refuses it otherwise.
    #[must_use]
    pub fn expected(&self) -> &Expected {
        &self.expected
    }

    /// What changes.
    #[must_use]
    pub fn change(&self) -> &TurnChange {
        &self.change
    }
}
