//! The store's side of delivering mail to a worker (FEAT-002 design, "Mail lifecycle"): each
//! step is one call on the writer's thread and commits before the next starts.
//!
//! `workers` drives them in order for one worker: [`offer`], then the write to the worker's
//! input, then [`bind`]; later [`settle`] with what the agent reported, or [`abandon`] when
//! Descant ends the turn itself. Every change goes through `domain`'s types and the store's
//! write rule.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use descant_domain::ids::{AgentTurnId, ParticipantId, ParticipantKind, SessionId, TeamId, TurnId};
use descant_domain::turn::{
    AbandonCause, Failure, MAX_RETRIES, OpenTurn, ReportedEnd, Settlement, UnfinishedReason,
    UnfinishedTurn,
};
use descant_store::{Alert, Hold, OfferedMail, RecordKind, Store, StoreError};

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
    // A worker held after failed turns is offered nothing until a retry (CHG-001).
    if session.is_none() && store.hold_of(worker)?.held.is_some() {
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Settled {
    /// It ended the open turn, completed: its batch is acknowledged.
    Completed,
    /// It ended the open turn unfinished: its batch is pending again, marked redelivered.
    Unfinished,
    /// It ended the open turn as the second failure of the provider in a row: the worker is
    /// held, its batch pending again, and these participants alerted.
    Held(Vec<ParticipantId>),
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
            return end_unfinished(store, team, worker, unfinished, end.failure.as_ref());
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
    end_unfinished(store, team, worker, turn.abandon(cause), None).map(|_| ())
}

/// Ends `worker`'s open turn, if it has one, because the agent refused to start it, for
/// `failure` when the agent said why: a refusal of its provider counts towards a hold.
pub(crate) fn refused(
    store: &mut Store,
    team: TeamId,
    worker: ParticipantId,
    failure: Option<&Failure>,
) -> Result<Settled, StoreError> {
    let Some(turn) = store.open_turn_of(worker)? else {
        return Ok(Settled::Stray);
    };
    end_unfinished(store, team, worker, turn.refused(failure), failure)
}

/// Returns an unfinished turn's batch to pending, marked redelivered; at the second failure of
/// the worker's provider in a row, with the hold and its alerts in the same transaction.
fn end_unfinished(
    store: &mut Store,
    team: TeamId,
    worker: ParticipantId,
    unfinished: UnfinishedTurn,
    failure: Option<&Failure>,
) -> Result<Settled, StoreError> {
    let id = unfinished.id();
    let offered = store.offered_in(id)?;
    let reason = unfinished.reason();
    let ended = unfinished_detail(&unfinished);
    let batch = unfinished
        .return_batch(&offered)
        .map_err(|e| StoreError::Corrupt(format!("ending turn {}: {e:?}", id.get())))?;
    if reason.is_provider() {
        // This turn's failure is not written yet: it is the one more.
        let failures = store.provider_failures(worker)?.saturating_add(1);
        let retries = store.hold_of(worker)?.retries;
        if descant_domain::turn::holds(failures, retries) {
            let hold = Hold {
                team,
                worker,
                turn: id,
                // The turn's end is in the hold's record, written with it.
                detail: format!(
                    "{ended}; worker {} is held after {failures} failed turns of its provider \
                     since its last completed turn, and a retry offers its mail again",
                    worker.get()
                ),
            };
            let alerts = alerts(store, team, worker, id, &Words::Held(failure))?;
            store.apply_holding(&batch, &hold, &alerts)?;
            return Ok(Settled::Held(alerts.iter().map(|a| a.recipient).collect()));
        }
    }
    store.append_record(team, Some(worker), RecordKind::Abandoned, &ended)?;
    store.apply(&batch)?;
    Ok(Settled::Unfinished)
}

/// What an alert says.
pub(crate) enum Words<'a> {
    /// The worker is held, after its provider's failure, in the agent's words when it gave any.
    Held(Option<&'a Failure>),
    /// The worker's agent is waiting on its provider in its open turn, in its words.
    Waiting(&'a str),
}

/// One alert about `worker` for each of its recipients (FEAT-004 design, "Failed turns reported
/// upward"): the participant that started it, or the Human when that participant is a worker
/// that does not run; and, when the worker is the assignee of assignments not yet final, the
/// participant that dispatched each, the alert then naming them. Each recipient gets one. Its
/// client id names the worker, the turn and the recipient, so a repeat writes nothing; the
/// agent's words are given as a JSON string, so a recipient reads them as data.
pub(crate) fn alerts(
    store: &Store,
    team: TeamId,
    worker: ParticipantId,
    turn: TurnId,
    words: &Words<'_>,
) -> Result<Vec<Alert>, StoreError> {
    let members = store.members(team)?;
    let Some(me) = members.iter().find(|m| m.id == worker) else {
        return Ok(Vec::new());
    };
    let Some(human) = members.iter().find(|m| m.kind == ParticipantKind::Human) else {
        return Ok(Vec::new());
    };
    // The starter, while it can act on the alert: it runs, is not held itself, and has a
    // retry left; else the Human, as the waiting view names it.
    let recipient = match me.started_by {
        Some(by) if by != human.id => {
            let runs = store.worker(by)?.is_some_and(|w| w.process.is_some());
            let held = members.iter().any(|m| m.id == by && m.held);
            if runs && !held && me.retries < MAX_RETRIES {
                by
            } else {
                human.id
            }
        }
        _ => human.id,
    };
    let assigned = store.open_assignments_of(team, worker)?;
    let mut recipients = BTreeSet::from([recipient]);
    recipients.extend(
        assigned
            .iter()
            .filter_map(|(_, dispatcher)| *dispatcher)
            .filter(|dispatcher| *dispatcher != worker),
    );
    let (prefix, mut says, error) = match words {
        Words::Held(failure) => (
            "held",
            format!(
                "worker {} (role `{}`) is held: its model provider failed its turns twice in a \
                 row since its last completed turn or retry. Its mail waits, pending, and nothing more is offered to it until it is \
                 retried: `retry` with participant {}, once the provider may answer again.",
                worker.get(),
                me.role,
                worker.get()
            ),
            failure.map_or("", |f| f.text.as_str()),
        ),
        Words::Waiting(text) => (
            "waiting",
            format!(
                "worker {} (role `{}`) is waiting on its model provider in turn {}; its agent \
                 retries on its own, and nothing is held.",
                worker.get(),
                me.role,
                turn.get()
            ),
            *text,
        ),
    };
    if !assigned.is_empty() {
        let ids: Vec<String> = assigned.iter().map(|(a, _)| a.get().to_string()).collect();
        let (noun, its) = if ids.len() == 1 {
            ("assignment", "it waits")
        } else {
            ("assignments", "they wait")
        };
        let _ = write!(
            says,
            " It is the assignee of {noun} {}, and {its} on it.",
            ids.join(", ")
        );
    }
    let error = serde_json::json!({ "agent_error": error });
    let body = format!("This alert is Descant's, not the worker's: {says}\n{error}");
    Ok(recipients
        .into_iter()
        .map(|recipient| Alert {
            team,
            worker,
            recipient,
            client_id: format!(
                "{prefix}:{}:{}:{}",
                worker.get(),
                turn.get(),
                recipient.get()
            ),
            body: body.clone(),
        })
        .collect())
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

/// The team record's words for a turn that ended unfinished.
fn unfinished_detail(turn: &UnfinishedTurn) -> String {
    let why = match turn.reason() {
        UnfinishedReason::Reported(outcome) => format!("the agent reported it {outcome:?}"),
        UnfinishedReason::ProviderFailed => {
            "the agent reported it failed by its model provider".to_owned()
        }
        UnfinishedReason::ProviderRefused => {
            "the agent did not start it, because of its model provider".to_owned()
        }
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
    format!(
        "turn {} ended unfinished: {why}; its mail is offered again",
        turn.id().get()
    )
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
