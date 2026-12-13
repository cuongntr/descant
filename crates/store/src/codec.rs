//! Rows to and from `domain` values. Every match is exhaustive, so a new state cannot be
//! stored or read without a decision here.

use descant_domain::batch::{MailRow, TurnRow};
use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, ParticipantKind, TurnId};
use descant_domain::mail::{Label, MailKind, MailState};
use descant_domain::turn::{AbandonCause, Outcome, UnfinishedReason};

use crate::{DeliveryOutcome, RecordKind, StoreError};

/// An id as SQLite stores it.
pub(crate) fn sql(id: u64) -> Result<i64, StoreError> {
    i64::try_from(id).map_err(|_| StoreError::Corrupt(format!("id {id} out of range")))
}

/// An id SQLite gave.
pub(crate) fn id(value: i64) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| StoreError::Corrupt(format!("negative id {value}")))
}

/// A mail's kind and reply as SQLite stores them.
pub(crate) fn label(kind: Option<String>, reply_to: Option<i64>) -> Result<Label, StoreError> {
    let kind = kind
        .map(|k| MailKind::named(&k).ok_or_else(|| StoreError::Corrupt(format!("mail kind `{k}`"))))
        .transpose()?;
    let reply_to = reply_to.map(id).transpose()?.map(MailId::new);
    Ok(Label { kind, reply_to })
}

pub(crate) fn kind_to_sql(kind: ParticipantKind) -> &'static str {
    match kind {
        ParticipantKind::Human => "human",
        ParticipantKind::Worker => "worker",
    }
}

pub(crate) fn kind_from_sql(text: &str) -> Result<ParticipantKind, StoreError> {
    match text {
        "human" => Ok(ParticipantKind::Human),
        "worker" => Ok(ParticipantKind::Worker),
        other => Err(StoreError::Corrupt(format!("participant kind {other:?}"))),
    }
}

pub(crate) fn record_kind_to_sql(kind: RecordKind) -> &'static str {
    match kind {
        RecordKind::Refusal => "refusal",
        RecordKind::Start => "start",
        RecordKind::Stop => "stop",
        RecordKind::StrayEnd => "stray_end",
        RecordKind::Abandoned => "abandoned",
        RecordKind::PermissionDenied => "permission_denied",
        RecordKind::Close => "close",
        RecordKind::Attendance => "attendance",
        RecordKind::Held => "held",
        RecordKind::Retry => "retry",
    }
}

pub(crate) fn record_kind_from_sql(text: &str) -> Result<RecordKind, StoreError> {
    match text {
        "refusal" => Ok(RecordKind::Refusal),
        "held" => Ok(RecordKind::Held),
        "retry" => Ok(RecordKind::Retry),
        "start" => Ok(RecordKind::Start),
        "stop" => Ok(RecordKind::Stop),
        "stray_end" => Ok(RecordKind::StrayEnd),
        "abandoned" => Ok(RecordKind::Abandoned),
        "permission_denied" => Ok(RecordKind::PermissionDenied),
        "close" => Ok(RecordKind::Close),
        "attendance" => Ok(RecordKind::Attendance),
        other => Err(StoreError::Corrupt(format!("record kind {other:?}"))),
    }
}

/// A mail's lifecycle columns: `(state, turn, redelivered)`.
pub(crate) type MailColumns = (&'static str, Option<i64>, bool);

pub(crate) fn mail_to_sql(row: MailRow) -> Result<MailColumns, StoreError> {
    let (state, turn) = match row.state {
        MailState::Recorded => ("recorded", None),
        MailState::Offered(t) => ("offered", Some(sql(t.get())?)),
        MailState::Acknowledged(t) => ("acknowledged", Some(sql(t.get())?)),
    };
    Ok((state, turn, row.redelivered))
}

pub(crate) fn mail_from_sql(
    recipient: i64,
    state: &str,
    turn: Option<i64>,
    redelivered: bool,
) -> Result<MailRow, StoreError> {
    let turn = turn.map(id).transpose()?.map(TurnId::new);
    let state = match (state, turn) {
        ("recorded", None) => MailState::Recorded,
        ("offered", Some(t)) => MailState::Offered(t),
        ("acknowledged", Some(t)) => MailState::Acknowledged(t),
        (other, _) => return Err(StoreError::Corrupt(format!("mail state {other:?}"))),
    };
    Ok(MailRow {
        recipient: ParticipantId::new(id(recipient)?),
        state,
        redelivered,
    })
}

/// A turn's columns: `(state, agent_turn, reason)`.
pub(crate) type TurnColumns = (&'static str, Option<String>, Option<&'static str>);

pub(crate) fn turn_to_sql(row: &TurnRow) -> TurnColumns {
    match row {
        TurnRow::Open(agent) => ("open", agent.as_ref().map(|a| a.as_str().to_owned()), None),
        TurnRow::Completed => ("completed", None, None),
        TurnRow::Unfinished(reason) => ("unfinished", None, Some(reason_to_sql(*reason))),
    }
}

pub(crate) fn turn_from_sql(
    state: &str,
    agent_turn: Option<String>,
    reason: Option<&str>,
) -> Result<TurnRow, StoreError> {
    match (state, reason) {
        ("open", None) => Ok(TurnRow::Open(agent_turn.map(AgentTurnId::new))),
        ("completed", None) => Ok(TurnRow::Completed),
        ("unfinished", Some(reason)) => Ok(TurnRow::Unfinished(reason_from_sql(reason)?)),
        (other, _) => Err(StoreError::Corrupt(format!("turn state {other:?}"))),
    }
}

fn reason_to_sql(reason: UnfinishedReason) -> &'static str {
    match reason {
        UnfinishedReason::Reported(Outcome::Completed) => "reported:completed",
        UnfinishedReason::Reported(Outcome::Interrupted) => "reported:interrupted",
        UnfinishedReason::Reported(Outcome::Failed) => "reported:failed",
        UnfinishedReason::Abandoned(AbandonCause::ProcessExited) => "abandoned:process_exited",
        UnfinishedReason::Abandoned(AbandonCause::DaemonRestarted) => "abandoned:daemon_restarted",
        UnfinishedReason::Abandoned(AbandonCause::WriteFailed) => "abandoned:write_failed",
        UnfinishedReason::Abandoned(AbandonCause::StartFailed) => "abandoned:start_failed",
        UnfinishedReason::Abandoned(AbandonCause::SessionLeft) => "abandoned:session_left",
        UnfinishedReason::Abandoned(AbandonCause::BatchNotSeen) => "abandoned:batch_not_seen",
        UnfinishedReason::ProviderFailed => "reported:failed:provider",
        UnfinishedReason::ProviderRefused => "abandoned:start_failed:provider",
    }
}

fn reason_from_sql(text: &str) -> Result<UnfinishedReason, StoreError> {
    Ok(match text {
        "reported:completed" => UnfinishedReason::Reported(Outcome::Completed),
        "reported:interrupted" => UnfinishedReason::Reported(Outcome::Interrupted),
        "reported:failed" => UnfinishedReason::Reported(Outcome::Failed),
        "reported:failed:provider" => UnfinishedReason::ProviderFailed,
        "abandoned:start_failed:provider" => UnfinishedReason::ProviderRefused,
        "abandoned:process_exited" => UnfinishedReason::Abandoned(AbandonCause::ProcessExited),
        "abandoned:daemon_restarted" => UnfinishedReason::Abandoned(AbandonCause::DaemonRestarted),
        "abandoned:write_failed" => UnfinishedReason::Abandoned(AbandonCause::WriteFailed),
        "abandoned:start_failed" => UnfinishedReason::Abandoned(AbandonCause::StartFailed),
        "abandoned:session_left" => UnfinishedReason::Abandoned(AbandonCause::SessionLeft),
        "abandoned:batch_not_seen" => UnfinishedReason::Abandoned(AbandonCause::BatchNotSeen),
        other => return Err(StoreError::Corrupt(format!("unfinished reason {other:?}"))),
    })
}

pub(crate) fn delivery_outcome_to_sql(outcome: DeliveryOutcome) -> &'static str {
    match outcome {
        DeliveryOutcome::Acknowledged => "acknowledged",
        DeliveryOutcome::Returned => "returned",
    }
}

pub(crate) fn delivery_outcome_from_sql(text: &str) -> Result<DeliveryOutcome, StoreError> {
    match text {
        "acknowledged" => Ok(DeliveryOutcome::Acknowledged),
        "returned" => Ok(DeliveryOutcome::Returned),
        other => Err(StoreError::Corrupt(format!("delivery outcome {other:?}"))),
    }
}
