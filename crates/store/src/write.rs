//! The write rule (FEAT-002 design, "The turn proof"). The checks run in a fixed order, the
//! same as the model store in `crates/domain/tests/common`, so both refuse a batch with several
//! faults for the same reason:
//!
//! 1. the turn's row is exactly the change's previous row, of the same participant and session
//!    ([`Refused::TurnRow`]);
//! 2. a turn opens, for no session, only for a worker ([`Refused::NotAWorker`]), and for a
//!    session only for the participant that session attends ([`Refused::NotAttended`],
//!    FEAT-003);
//! 3. that participant has no other open turn ([`Refused::SecondOpenTurn`]);
//! 4. each mail's row is exactly its change's previous row, as the batch left it so far
//!    ([`Refused::MailRow`]);
//! 5. a turn opens with every mail then pending for its participant
//!    ([`Refused::PendingLeftBehind`]);
//! 6. no mail stays offered in a turn that is not open ([`Refused::MailLeftOffered`]).
//!
//! A change of attendance ([`attendance_holds`]) applies its batches under these rules, then
//! leaves no turn open for a session that no longer attends its participant
//! ([`Refused::OpenTurnLeft`]).
//!
//! The caller runs this inside a transaction and commits only on `Ok`; on `Err` the
//! transaction is dropped and rolls back, so a refused batch changes nothing.

use descant_domain::batch::{Batch, MailChange, MailRow, Refused, TurnChange, TurnRow};
use descant_domain::ids::{MailId, ParticipantId, ParticipantKind};
use descant_domain::mail::{MailKind, MailState};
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
    if current != expected
        || (current.is_some() && read::turn_session(conn, change.turn())? != change.session())
    {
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
        if matches!(change.next(), TurnRow::Completed) {
            // A completed turn ends the count of retries (CHG-001, decision 5).
            conn.prepare_cached(
                "UPDATE participant SET retries = 0 WHERE id = ?1 AND retries > 0",
            )?
            .execute([sql(change.participant().get())?])?;
        }
        return Ok(None);
    }
    let owner = change.participant();
    match change.session() {
        None => {
            if !matches!(
                read::participant_of(conn, owner)?,
                Some((_, ParticipantKind::Worker))
            ) {
                return Err(Refused::NotAWorker(owner).into());
            }
        }
        Some(session) => {
            if read::attended_by(conn, owner)? != Some(session) {
                return Err(Refused::NotAttended(owner).into());
            }
        }
    }
    if read::open_turn_of(conn, owner)?.is_some() {
        return Err(Refused::SecondOpenTurn(owner).into());
    }
    let session = change.session().map(|s| sql(s.get())).transpose()?;
    conn.prepare_cached(
        "INSERT INTO turn (id, participant, session, state, agent_turn, reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute((turn, sql(owner.get())?, session, state, agent, reason))?;
    Ok(Some(owner))
}

/// A batch given with a change of attendance must end, unfinished because the session left, a
/// turn that change leaves behind: one still open for a session in `leaving`, the sessions that
/// stop attending. A completion, a batch for any other turn, or one that changes no turn is
/// refused.
pub(crate) fn left_behind(
    conn: &Connection,
    batch: &Batch,
    leaving: &[descant_domain::ids::SessionId],
) -> Result<(), StoreError> {
    use descant_domain::turn::{AbandonCause, UnfinishedReason};
    let left = TurnRow::Unfinished(UnfinishedReason::Abandoned(AbandonCause::SessionLeft));
    let Some(change) = batch.turn() else {
        return Err(Refused::NotLeftBehind(None).into());
    };
    let open = matches!(
        read::turn_row(conn, change.turn())?,
        Some((_, TurnRow::Open(_)))
    );
    let session = read::turn_session(conn, change.turn())?;
    if *change.next() == left && open && session.is_some_and(|s| leaving.contains(&s)) {
        Ok(())
    } else {
        Err(Refused::NotLeftBehind(Some(change.turn())).into())
    }
}

/// After a change of attendance: the first turn left open for a session that does not attend
/// its participant (any more), which refuses the change.
pub(crate) fn attendance_holds(conn: &Connection) -> Result<(), StoreError> {
    let left: Option<i64> = conn
        .prepare_cached(
            "SELECT t.id FROM turn t JOIN participant p ON p.id = t.participant
             WHERE t.state = 'open' AND t.session IS NOT NULL
               AND t.session IS NOT p.attended_by
             ORDER BY t.id LIMIT 1",
        )?
        .query_row([], |row| row.get(0))
        .optional()?;
    match left {
        Some(id) => {
            Err(Refused::OpenTurnLeft(descant_domain::ids::TurnId::new(codec::id(id)?)).into())
        }
        None => Ok(()),
    }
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

/// The id, recipient, body, kind and reply of a mail sent before with the same client id.
type Earlier = (i64, i64, String, Option<String>, Option<i64>);

pub(crate) fn send(conn: &Connection, new: &NewMail) -> Result<Sent, StoreError> {
    for p in [new.sender, new.recipient] {
        match read::participant_of(conn, p)? {
            Some((team, _)) if team == new.team => {}
            Some(_) | None => return Err(StoreError::NotInTeam),
        }
    }
    let sender = sql(new.sender.get())?;
    let kind = new.label.kind.map(MailKind::name);
    // An id no row can have is a missing mail, refused like any other (CHG-001, decision 3).
    let reply_to = match new.label.reply_to {
        Some(m) => Some(i64::try_from(m.get()).map_err(|_| StoreError::UnknownMail(m))?),
        None => None,
    };
    let earlier: Option<Earlier> = conn
        .prepare_cached(
            "SELECT id, recipient, body, kind, reply_to FROM mail
             WHERE sender = ?1 AND client_id = ?2",
        )?
        .query_row((sender, new.client_id.as_str()), |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .optional()?;
    if let Some((id, recipient, body, was_kind, was_reply)) = earlier {
        let id = MailId::new(codec::id(id)?);
        let same = recipient == sql(new.recipient.get())?
            && body == new.body.as_str()
            && was_kind.as_deref() == kind
            && was_reply == reply_to;
        return if same {
            Ok(Sent::Repeated(id))
        } else {
            Err(StoreError::ClientIdReused(id))
        };
    }
    if let Some(replied) = new.label.reply_to {
        // Only a mail of this team that the sender sent or received; a missing one and one it
        // may not see are refused alike, so the refusal tells nothing of other mail.
        let visible: Option<i64> = conn
            .prepare_cached(
                "SELECT id FROM mail WHERE id = ?1 AND team = ?2 AND (sender = ?3 OR recipient = ?3)",
            )?
            .query_row((sql(replied.get())?, sql(new.team.get())?, sender), |row| row.get(0))
            .optional()?;
        if visible.is_none() {
            return Err(StoreError::UnknownMail(replied));
        }
    }
    let (state, turn, redelivered) = codec::mail_to_sql(MailRow::recorded(new.recipient))?;
    conn.prepare_cached(
        "INSERT INTO mail (team, sender, recipient, client_id, body, state, turn, redelivered,
                           kind, reply_to)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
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
        kind,
        reply_to,
    ))?;
    Ok(Sent::Recorded(MailId::new(codec::id(
        conn.last_insert_rowid(),
    )?)))
}
