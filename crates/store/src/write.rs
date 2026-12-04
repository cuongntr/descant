//! The write rule (FEAT-002 design, "The turn proof"). The checks run in a fixed order, the
//! same as the model store in `crates/domain/tests/common`, so both refuse a batch with several
//! faults for the same reason:
//!
//! 1. the turn's row is exactly the change's previous row, of the same participant
//!    ([`Refused::TurnRow`]);
//! 2. a turn opens only for a worker ([`Refused::NotAWorker`]);
//! 3. that worker has no other open turn ([`Refused::SecondOpenTurn`]);
//! 4. each mail's row is exactly its change's previous row, as the batch left it so far
//!    ([`Refused::MailRow`]);
//! 5. a turn opens with every mail then pending for its worker ([`Refused::PendingLeftBehind`]);
//! 6. no mail stays offered in a turn that is not open ([`Refused::MailLeftOffered`]).
//!
//! The caller runs this inside a transaction and commits only on `Ok`; on `Err` the
//! transaction is dropped and rolls back, so a refused batch changes nothing.

use descant_domain::batch::{Batch, MailChange, MailRow, Refused, TurnChange, TurnRow};
use descant_domain::ids::{MailId, ParticipantId, ParticipantKind};
use descant_domain::mail::MailState;
use rusqlite::{Connection, OptionalExtension};

use crate::codec::{self, sql};
use crate::read;
use crate::{DeliveryOutcome, NewMail, Sent, StoreError};

pub(crate) fn apply(conn: &Connection, batch: &Batch) -> Result<(), StoreError> {
    let opened = match batch.turn() {
        Some(change) => write_turn(conn, change)?,
        None => None,
    };
    for change in batch.mails() {
        write_mail(conn, change)?;
    }
    if let Some(worker) = opened {
        let left: Option<i64> = conn
            .prepare_cached(
                "SELECT id FROM mail WHERE recipient = ?1 AND state = 'recorded' ORDER BY id LIMIT 1",
            )?
            .query_row([sql(worker.get())?], |row| row.get(0))
            .optional()?;
        if let Some(id) = left {
            return Err(Refused::PendingLeftBehind(MailId::new(codec::id(id)?)).into());
        }
    }
    if let Some(id) = left_offered(conn, batch)? {
        return Err(Refused::MailLeftOffered(id).into());
    }
    Ok(())
}

/// The first mail this batch leaves offered in a turn that is not open. Every earlier batch
/// passed this check, and `domain` offers mail only in the batch that opens the turn, so only a
/// batch that ends a turn can leave such a mail: one still offered in that turn.
fn left_offered(conn: &Connection, batch: &Batch) -> Result<Option<MailId>, StoreError> {
    match batch.turn() {
        Some(change) if !matches!(change.next(), TurnRow::Open(_)) => {
            Ok(read::offered_in(conn, change.turn())?
                .first()
                .map(descant_domain::mail::Mail::id))
        }
        Some(_) | None => Ok(None),
    }
}

/// Checks and writes a turn change; returns the worker when it opens a turn.
fn write_turn(conn: &Connection, change: &TurnChange) -> Result<Option<ParticipantId>, StoreError> {
    let current = read::turn_row(conn, change.turn())?;
    let expected = change
        .previous()
        .map(|row| (change.participant(), row.clone()));
    if current != expected {
        return Err(Refused::TurnRow(change.turn()).into());
    }
    let (state, agent, reason) = codec::turn_to_sql(change.next());
    let turn = sql(change.turn().get())?;
    if expected.is_some() {
        conn.prepare_cached(
            "UPDATE turn SET state = ?2, agent_turn = coalesce(?3, agent_turn), reason = ?4
             WHERE id = ?1",
        )?
        .execute((turn, state, agent, reason))?;
        return Ok(None);
    }
    let worker = change.participant();
    if !matches!(
        read::participant_of(conn, worker)?,
        Some((_, ParticipantKind::Worker))
    ) {
        return Err(Refused::NotAWorker(worker).into());
    }
    if read::open_turn_of(conn, worker)?.is_some() {
        return Err(Refused::SecondOpenTurn(worker).into());
    }
    conn.prepare_cached(
        "INSERT INTO turn (id, participant, state, agent_turn, reason) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute((turn, sql(worker.get())?, state, agent, reason))?;
    Ok(Some(worker))
}

fn write_mail(conn: &Connection, change: &MailChange) -> Result<(), StoreError> {
    if read::mail_row(conn, change.mail())? != Some(change.previous()) {
        return Err(Refused::MailRow(change.mail()).into());
    }
    let mail = sql(change.mail().get())?;
    let (state, turn, redelivered) = codec::mail_to_sql(change.next())?;
    conn.prepare_cached("UPDATE mail SET state = ?2, turn = ?3, redelivered = ?4 WHERE id = ?1")?
        .execute((mail, state, turn, redelivered))?;
    let ended = |turn: descant_domain::ids::TurnId, outcome| -> Result<(), StoreError> {
        conn.prepare_cached("UPDATE delivery SET outcome = ?3 WHERE mail = ?1 AND turn = ?2")?
            .execute((
                mail,
                sql(turn.get())?,
                codec::delivery_outcome_to_sql(outcome),
            ))?;
        Ok(())
    };
    match (change.previous().state, change.next().state) {
        (_, MailState::Offered(t)) => {
            conn.prepare_cached("INSERT INTO delivery (mail, turn) VALUES (?1, ?2)")?
                .execute((mail, sql(t.get())?))?;
        }
        (MailState::Offered(t), MailState::Acknowledged(_)) => {
            ended(t, DeliveryOutcome::Acknowledged)?;
        }
        (MailState::Offered(t), MailState::Recorded) => ended(t, DeliveryOutcome::Returned)?,
        (
            MailState::Recorded | MailState::Acknowledged(_),
            MailState::Recorded | MailState::Acknowledged(_),
        ) => {}
    }
    Ok(())
}

pub(crate) fn send(conn: &Connection, new: &NewMail) -> Result<Sent, StoreError> {
    for p in [new.sender, new.recipient] {
        match read::participant_of(conn, p)? {
            Some((team, _)) if team == new.team => {}
            Some(_) | None => return Err(StoreError::NotInTeam),
        }
    }
    let sender = sql(new.sender.get())?;
    let earlier: Option<(i64, i64, String)> = conn
        .prepare_cached(
            "SELECT id, recipient, body FROM mail WHERE sender = ?1 AND client_id = ?2",
        )?
        .query_row((sender, new.client_id.as_str()), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    if let Some((id, recipient, body)) = earlier {
        let id = MailId::new(codec::id(id)?);
        let same = recipient == sql(new.recipient.get())? && body == new.body.as_str();
        return if same {
            Ok(Sent::Repeated(id))
        } else {
            Err(StoreError::ClientIdReused(id))
        };
    }
    let (state, turn, redelivered) = codec::mail_to_sql(MailRow::recorded(new.recipient))?;
    conn.prepare_cached(
        "INSERT INTO mail (team, sender, recipient, client_id, body, state, turn, redelivered)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?
    .execute((
        sql(new.team.get())?,
        sender,
        sql(new.recipient.get())?,
        new.client_id.as_str(),
        new.body.as_str(),
        state,
        turn,
        redelivered,
    ))?;
    Ok(Sent::Recorded(MailId::new(codec::id(
        conn.last_insert_rowid(),
    )?)))
}
