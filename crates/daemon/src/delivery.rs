//! The store's side of delivering mail to a worker (FEAT-002 design, "Mail lifecycle"): each
//! step is one call on the writer's thread and commits before the next starts.
//!
//! `workers` drives them in order for one worker: [`offer`], then the write to the worker's
//! input, then [`bind`]; later [`settle`] with what the agent reported, or [`abandon`] when
//! Descant ends the turn itself. Every change goes through `domain`'s types and the store's
//! write rule.

use descant_domain::ids::{AgentTurnId, ParticipantId, SessionId, TeamId, TurnId};
use descant_domain::turn::{
    AbandonCause, OpenTurn, ReportedEnd, Settlement, UnfinishedReason, UnfinishedTurn,
};
use descant_store::{OfferedMail, RecordKind, Store, StoreError};

/// A batch offered in a newly opened turn.
#[derive(Debug)]
pub(crate) struct Offered {
    pub(crate) turn: TurnId,
    pub(crate) mails: Vec<OfferedMail>,
}

/// Opens a turn for `worker` and offers it all its pending mail, in one transaction; `None`
/// when it has no pending mail or already has an open turn.
pub(crate) fn offer(
    store: &mut Store,
    worker: ParticipantId,
) -> Result<Option<Offered>, StoreError> {
    offer_to(store, worker, None)
}

/// [`offer`] to `participant`, the Human's participant of a team, in a turn of `session`, the
/// session attending it.
pub(crate) fn offer_attended(
    store: &mut Store,
    participant: ParticipantId,
    session: SessionId,
) -> Result<Option<Offered>, StoreError> {
    offer_to(store, participant, Some(session))
}

fn offer_to(
    store: &mut Store,
    worker: ParticipantId,
    session: Option<SessionId>,
) -> Result<Option<Offered>, StoreError> {
    if store.open_turn_of(worker)?.is_some() {
        return Ok(None);
    }
    let pending = store.pending_for(worker)?;
    if pending.is_empty() {
        return Ok(None);
    }
    let id = store.next_turn_id()?;
    let opened = match session {
        None => OpenTurn::open(id, worker, None, &pending),
        Some(session) => OpenTurn::open_attended(id, worker, session, None, &pending),
    };
    let (turn, batch) =
        opened.map_err(|e| StoreError::Corrupt(format!("offering to {}: {e:?}", worker.get())))?;
    store.apply(&batch)?;
    let mails = store.offered_mails(turn.id())?;
    Ok(Some(Offered {
        turn: turn.id(),
        mails,
    }))
}

/// Binds `worker`'s open turn, `turn`, to the agent's id for it.
pub(crate) fn bind(
    store: &mut Store,
    worker: ParticipantId,
    turn: TurnId,
    agent_turn: AgentTurnId,
) -> Result<(), StoreError> {
    let mut open = open_turn(store, worker, turn)?;
    let batch = open
        .bind(agent_turn)
        .map_err(|e| StoreError::Corrupt(format!("binding turn {}: {e:?}", turn.get())))?;
    store.apply(&batch)
}

/// How a reported end left `worker`'s turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Settled {
    /// It ended the open turn, completed: its batch is acknowledged.
    Completed,
    /// It ended the open turn unfinished: its batch is pending again, marked redelivered.
    Unfinished,
    /// It named no open turn; it is in the team's record and changed nothing.
    Stray,
}

/// Gives the agent's reported end to `worker`'s open turn: a completed turn acknowledges its
/// batch, any other end returns it to pending, marked redelivered; an end that names no open
/// turn changes nothing and is written to the team's record.
pub(crate) fn settle(
    store: &mut Store,
    team: TeamId,
    worker: ParticipantId,
    end: &ReportedEnd,
) -> Result<Settled, StoreError> {
    let Some(turn) = store.open_turn_of(worker)? else {
        record_stray(store, team, worker, end)?;
        return Ok(Settled::Stray);
    };
    let id = turn.id();
    let offered = store.offered_in(id)?;
    let (batch, settled) = match turn.settle(end) {
        Settlement::Completed(completed) => (completed.acknowledge(&offered), Settled::Completed),
        Settlement::Unfinished(unfinished) => {
            record_unfinished(store, team, worker, &unfinished)?;
            (unfinished.return_batch(&offered), Settled::Unfinished)
        }
        Settlement::Stray(_) => {
            record_stray(store, team, worker, end)?;
            return Ok(Settled::Stray);
        }
    };
    let batch =
        batch.map_err(|e| StoreError::Corrupt(format!("ending turn {}: {e:?}", id.get())))?;
    store.apply(&batch)?;
    Ok(settled)
}

/// Ends `worker`'s open turn, if it has one, for a reason Descant observed itself; its batch
/// goes back to pending, marked redelivered.
pub(crate) fn abandon(
    store: &mut Store,
    team: TeamId,
    worker: ParticipantId,
    cause: AbandonCause,
) -> Result<(), StoreError> {
    let Some(turn) = store.open_turn_of(worker)? else {
        return Ok(());
    };
    let id = turn.id();
    let offered = store.offered_in(id)?;
    let unfinished = turn.abandon(cause);
    record_unfinished(store, team, worker, &unfinished)?;
    let batch = unfinished
        .return_batch(&offered)
        .map_err(|e| StoreError::Corrupt(format!("ending turn {}: {e:?}", id.get())))?;
    store.apply(&batch)
}

fn open_turn(store: &Store, worker: ParticipantId, turn: TurnId) -> Result<OpenTurn, StoreError> {
    match store.open_turn_of(worker)? {
        Some(open) if open.id() == turn => Ok(open),
        _ => Err(StoreError::Corrupt(format!(
            "turn {} of worker {} is no longer open",
            turn.get(),
            worker.get()
        ))),
    }
}

fn record_unfinished(
    store: &mut Store,
    team: TeamId,
    worker: ParticipantId,
    turn: &UnfinishedTurn,
) -> Result<(), StoreError> {
    let why = match turn.reason() {
        UnfinishedReason::Reported(outcome) => format!("the agent reported it {outcome:?}"),
        UnfinishedReason::Abandoned(cause) => match cause {
            AbandonCause::ProcessExited => "the worker's process ended".to_owned(),
            AbandonCause::DaemonRestarted => "it was open when the daemon started".to_owned(),
            AbandonCause::WriteFailed => {
                "the worker did not read its input in time, and was stopped".to_owned()
            }
            AbandonCause::StartFailed => "the agent did not start the turn".to_owned(),
            AbandonCause::SessionLeft => {
                "the session it was opened for stopped attending".to_owned()
            }
            AbandonCause::BatchNotSeen => {
                "its batch's mark is not in the session's transcript".to_owned()
            }
        },
    };
    let detail = format!(
        "turn {} ended unfinished: {why}; its mail is offered again",
        turn.id().get()
    );
    store.append_record(team, Some(worker), RecordKind::Abandoned, &detail)
}

fn record_stray(
    store: &mut Store,
    team: TeamId,
    worker: ParticipantId,
    end: &ReportedEnd,
) -> Result<(), StoreError> {
    let named = end.agent_turn.as_ref().map_or_else(
        || "no turn".to_owned(),
        |id| format!("turn `{}`", id.as_str()),
    );
    let detail = format!(
        "the agent reported the end of {named} ({:?}), which is not the open turn; it settled \
         nothing",
        end.outcome
    );
    store.append_record(team, Some(worker), RecordKind::StrayEnd, &detail)
}
