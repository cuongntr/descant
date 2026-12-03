//! Reads. Everything comes back as plain `domain` values or rows, which cannot be written back.

use descant_domain::batch::{MailRow, TurnRow};
use descant_domain::ids::{MailId, ParticipantId, ParticipantKind, TeamId, TurnId};
use descant_domain::mail::{Body, Mail};
use descant_domain::turn::OpenTurn;
use rusqlite::{Connection, OptionalExtension, Row};

use crate::codec::{self, sql};
use crate::{RecordKind, Store, StoreError};

/// One entry of a team's record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordEntry {
    /// The participant it is about, if any.
    pub participant: Option<ParticipantId>,
    /// What kind of entry it is.
    pub kind: RecordKind,
    /// What happened, in words.
    pub detail: String,
    /// When, in seconds since the Unix epoch.
    pub at: i64,
}

/// How an offer of a mail in a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryOutcome {
    /// The turn completed and acknowledged the mail.
    Acknowledged,
    /// The turn ended unfinished and the mail went back to pending, marked redelivered.
    Returned,
}

/// One offer of a mail in a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delivery {
    /// The turn it was offered in.
    pub turn: TurnId,
    /// How that turn ended for it; `None` while the turn is open.
    pub outcome: Option<DeliveryOutcome>,
}

const MAIL_COLUMNS: &str = "id, recipient, state, turn, redelivered";

fn mail(row: &Row<'_>) -> Result<Mail, StoreError> {
    let state: String = row.get(2)?;
    let mail_row = codec::mail_from_sql(row.get(1)?, &state, row.get(3)?, row.get(4)?)?;
    Ok(Mail::restore(
        MailId::new(codec::id(row.get(0)?)?),
        mail_row,
    ))
}

fn mails(conn: &Connection, filter: &str, param: i64) -> Result<Vec<Mail>, StoreError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {MAIL_COLUMNS} FROM mail WHERE {filter} ORDER BY id"
    ))?;
    let mut rows = stmt.query([param])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(mail(row)?);
    }
    Ok(out)
}

pub(crate) fn mail_row(conn: &Connection, id: MailId) -> Result<Option<MailRow>, StoreError> {
    Ok(mails(conn, "id = ?1", sql(id.get())?)?
        .first()
        .map(Mail::row))
}

pub(crate) fn pending_for(conn: &Connection, p: ParticipantId) -> Result<Vec<Mail>, StoreError> {
    mails(conn, "recipient = ?1 AND state = 'recorded'", sql(p.get())?)
}

pub(crate) fn offered_in(conn: &Connection, turn: TurnId) -> Result<Vec<Mail>, StoreError> {
    mails(conn, "turn = ?1 AND state = 'offered'", sql(turn.get())?)
}

pub(crate) fn turn_row(
    conn: &Connection,
    id: TurnId,
) -> Result<Option<(ParticipantId, TurnRow)>, StoreError> {
    let found = conn
        .prepare_cached("SELECT participant, state, agent_turn, reason FROM turn WHERE id = ?1")?
        .query_row([sql(id.get())?], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .optional()?;
    let Some((participant, state, agent, reason)) = found else {
        return Ok(None);
    };
    let row = codec::turn_from_sql(&state, agent, reason.as_deref())?;
    Ok(Some((ParticipantId::new(codec::id(participant)?), row)))
}

fn open_turns_where(
    conn: &Connection,
    filter: &str,
    param: i64,
) -> Result<Vec<OpenTurn>, StoreError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT id, participant, agent_turn FROM turn WHERE state = 'open' AND {filter} ORDER BY id"
    ))?;
    let mut rows = stmt.query([param])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let agent: Option<String> = row.get(2)?;
        out.push(OpenTurn::restore(
            TurnId::new(codec::id(row.get(0)?)?),
            ParticipantId::new(codec::id(row.get(1)?)?),
            agent.map(descant_domain::ids::AgentTurnId::new),
        ));
    }
    Ok(out)
}

pub(crate) fn open_turns(conn: &Connection) -> Result<Vec<OpenTurn>, StoreError> {
    open_turns_where(conn, "?1 = ?1", 0)
}

pub(crate) fn open_turn_of(
    conn: &Connection,
    p: ParticipantId,
) -> Result<Option<OpenTurn>, StoreError> {
    Ok(open_turns_where(conn, "participant = ?1", sql(p.get())?)?.pop())
}

pub(crate) fn participant_of(
    conn: &Connection,
    p: ParticipantId,
) -> Result<Option<(TeamId, ParticipantKind)>, StoreError> {
    let found = conn
        .prepare_cached("SELECT team, kind FROM participant WHERE id = ?1")?
        .query_row([sql(p.get())?], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .optional()?;
    let Some((team, kind)) = found else {
        return Ok(None);
    };
    Ok(Some((
        TeamId::new(codec::id(team)?),
        codec::kind_from_sql(&kind)?,
    )))
}

impl Store {
    /// A mail, if it exists.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn mail(&self, id: MailId) -> Result<Option<Mail>, StoreError> {
        Ok(mail_row(&self.conn, id)?.map(|row| Mail::restore(id, row)))
    }

    /// A mail's text, if the mail exists.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn body(&self, id: MailId) -> Result<Option<Body>, StoreError> {
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM mail WHERE id = ?1",
                [sql(id.get())?],
                |row| row.get(0),
            )
            .optional()?;
        Ok(text.map(Body::new))
    }

    /// The mail recorded for a participant and not yet offered, oldest first.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn pending_for(&self, participant: ParticipantId) -> Result<Vec<Mail>, StoreError> {
        pending_for(&self.conn, participant)
    }

    /// The mail offered in a turn.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn offered_in(&self, turn: TurnId) -> Result<Vec<Mail>, StoreError> {
        offered_in(&self.conn, turn)
    }

    /// A turn's row and its participant, if the turn exists.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn turn(&self, id: TurnId) -> Result<Option<(ParticipantId, TurnRow)>, StoreError> {
        turn_row(&self.conn, id)
    }

    /// A participant's open turn, if it has one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn open_turn_of(&self, participant: ParticipantId) -> Result<Option<OpenTurn>, StoreError> {
        open_turn_of(&self.conn, participant)
    }

    /// Every open turn.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn open_turns(&self) -> Result<Vec<OpenTurn>, StoreError> {
        open_turns(&self.conn)
    }

    /// An id no turn has, for the next turn to open. If two batches open turns with the same
    /// id, the write rule refuses the second.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn next_turn_id(&self) -> Result<TurnId, StoreError> {
        let next: i64 =
            self.conn
                .query_row("SELECT coalesce(max(id), 0) + 1 FROM turn", [], |row| {
                    row.get(0)
                })?;
        Ok(TurnId::new(codec::id(next)?))
    }

    /// A participant's team and kind, if it exists.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn participant(
        &self,
        participant: ParticipantId,
    ) -> Result<Option<(TeamId, ParticipantKind)>, StoreError> {
        participant_of(&self.conn, participant)
    }

    /// Every offer of a mail, oldest first.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn deliveries(&self, mail: MailId) -> Result<Vec<Delivery>, StoreError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT turn, outcome FROM delivery WHERE mail = ?1 ORDER BY turn")?;
        let mut rows = stmt.query([sql(mail.get())?])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let outcome: Option<String> = row.get(1)?;
            let outcome = match outcome.as_deref() {
                None => None,
                Some("acknowledged") => Some(DeliveryOutcome::Acknowledged),
                Some("returned") => Some(DeliveryOutcome::Returned),
                Some(other) => {
                    return Err(StoreError::Corrupt(format!("delivery outcome {other:?}")));
                }
            };
            out.push(Delivery {
                turn: TurnId::new(codec::id(row.get(0)?)?),
                outcome,
            });
        }
        Ok(out)
    }

    /// A team's record, oldest first.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn records(&self, team: TeamId) -> Result<Vec<RecordEntry>, StoreError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT participant, kind, detail, at FROM record WHERE team = ?1 ORDER BY id",
        )?;
        let mut rows = stmt.query([sql(team.get())?])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let participant: Option<i64> = row.get(0)?;
            let kind: String = row.get(1)?;
            out.push(RecordEntry {
                participant: participant
                    .map(codec::id)
                    .transpose()?
                    .map(ParticipantId::new),
                kind: codec::record_kind_from_sql(&kind)?,
                detail: row.get(2)?,
                at: row.get(3)?,
            });
        }
        Ok(out)
    }
}
