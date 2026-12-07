//! Reads. Everything comes back as plain `domain` values or rows, which cannot be written back.
//!
//! The queries the waiting view and status depend on read through the partial indexes of open
//! states (`mail_pending`, `mail_offered`, `turn_one_open`), so history does not slow them.

use descant_domain::authorize::{Member, Membership};
use descant_domain::batch::{MailRow, TurnRow};
use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, ParticipantKind, TeamId, TurnId};
use descant_domain::mail::{Body, Mail};
use descant_domain::score::RoleName;
use descant_domain::turn::OpenTurn;
use rusqlite::{Connection, OptionalExtension, Params, Row};

use crate::codec::{self, sql};
use crate::{Process, RecordKind, Store, StoreError};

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

/// A team as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    /// Its id.
    pub id: TeamId,
    /// Its name, unique among the user's teams.
    pub name: String,
    /// The name of the score it was founded from.
    pub score: String,
}

/// A worker as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worker {
    pub id: ParticipantId,
    pub team: TeamId,
    pub role: RoleName,
    /// The agent's name, as `config.toml` gives it.
    pub agent: String,
    /// The participant that started it.
    pub started_by: Option<ParticipantId>,
    /// Its process while it runs.
    pub process: Option<Process>,
    /// Its team's directory, where it runs.
    pub directory: String,
}

/// A mail offered in a turn, with what the worker is given of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedMail {
    pub mail: MailId,
    pub from: ParticipantId,
    pub from_role: RoleName,
    pub redelivered: bool,
    pub body: Body,
}

/// A mail to the Human, which stays pending: the Human has no turns to acknowledge it with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HumanMail {
    pub team: String,
    pub mail: MailId,
    pub from: ParticipantId,
    pub from_role: RoleName,
    pub body: Body,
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

/// The columns [`worker_row`] reads, for the workers of kind `?1`.
const WORKER: &str = "SELECT p.id, p.team, p.role, p.agent, p.started_by, p.pid, p.pid_start,
                             p.pid_boot, t.directory
                      FROM participant p JOIN team t ON t.id = p.team WHERE p.kind = ?1";

fn worker_row(row: &Row<'_>) -> Result<Worker, StoreError> {
    let pid: Option<u32> = row.get(5)?;
    let start: Option<i64> = row.get(6)?;
    let boot: Option<String> = row.get(7)?;
    let process = match (pid, start, boot) {
        (Some(pid), Some(start), Some(boot)) => Some(Process {
            pid,
            start: codec::id(start)?,
            boot: u128::from_str_radix(&boot, 16)
                .map_err(|_| StoreError::Corrupt(format!("boot id {boot:?}")))?,
        }),
        _ => None,
    };
    Ok(Worker {
        id: ParticipantId::new(codec::id(row.get(0)?)?),
        team: TeamId::new(codec::id(row.get(1)?)?),
        role: role_name(&row.get::<_, String>(2)?)?,
        agent: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        started_by: participant_id(row.get(4)?)?,
        process,
        directory: row.get(8)?,
    })
}

fn role_name(text: &str) -> Result<RoleName, StoreError> {
    RoleName::new(text).ok_or_else(|| StoreError::Corrupt(format!("role name {text:?}")))
}

fn participant_id(value: Option<i64>) -> Result<Option<ParticipantId>, StoreError> {
    Ok(value.map(codec::id).transpose()?.map(ParticipantId::new))
}

/// Runs a query and decodes every row, stopping at the first error.
fn all<T>(
    conn: &Connection,
    query: &str,
    params: impl Params,
    decode: impl FnMut(&Row<'_>) -> Result<T, StoreError>,
) -> Result<Vec<T>, StoreError> {
    conn.prepare_cached(query)?
        .query_and_then(params, decode)?
        .collect()
}

/// Runs a query and decodes its first row, if any.
fn first<T>(
    conn: &Connection,
    query: &str,
    params: impl Params,
    decode: impl FnMut(&Row<'_>) -> Result<T, StoreError>,
) -> Result<Option<T>, StoreError> {
    conn.prepare_cached(query)?
        .query_and_then(params, decode)?
        .next()
        .transpose()
}

fn membership(row: &Row<'_>) -> Result<Membership, StoreError> {
    Ok(Membership {
        team: TeamId::new(codec::id(row.get(0)?)?),
        name: row.get(1)?,
        participant: ParticipantId::new(codec::id(row.get(2)?)?),
    })
}

fn mail(row: &Row<'_>) -> Result<Mail, StoreError> {
    let state: String = row.get(2)?;
    let mail_row = codec::mail_from_sql(row.get(1)?, &state, row.get(3)?, row.get(4)?)?;
    Ok(Mail::restore(
        MailId::new(codec::id(row.get(0)?)?),
        mail_row,
    ))
}

fn open_turn(row: &Row<'_>) -> Result<OpenTurn, StoreError> {
    let agent: Option<String> = row.get(2)?;
    Ok(OpenTurn::restore(
        TurnId::new(codec::id(row.get(0)?)?),
        ParticipantId::new(codec::id(row.get(1)?)?),
        agent.map(AgentTurnId::new),
    ))
}

pub(crate) fn mail_row(conn: &Connection, id: MailId) -> Result<Option<MailRow>, StoreError> {
    let query = "SELECT id, recipient, state, turn, redelivered FROM mail WHERE id = ?1";
    Ok(first(conn, query, [sql(id.get())?], mail)?.map(|m| m.row()))
}

pub(crate) fn pending_for(conn: &Connection, p: ParticipantId) -> Result<Vec<Mail>, StoreError> {
    let query = "SELECT id, recipient, state, turn, redelivered FROM mail
                 WHERE recipient = ?1 AND state = 'recorded' ORDER BY id";
    all(conn, query, [sql(p.get())?], mail)
}

pub(crate) fn offered_in(conn: &Connection, turn: TurnId) -> Result<Vec<Mail>, StoreError> {
    let query = "SELECT id, recipient, state, turn, redelivered FROM mail
                 WHERE turn = ?1 AND state = 'offered' ORDER BY id";
    all(conn, query, [sql(turn.get())?], mail)
}

pub(crate) fn turn_row(
    conn: &Connection,
    id: TurnId,
) -> Result<Option<(ParticipantId, TurnRow)>, StoreError> {
    let query = "SELECT participant, state, agent_turn, reason FROM turn WHERE id = ?1";
    first(conn, query, [sql(id.get())?], |row| {
        let state: String = row.get(1)?;
        let reason: Option<String> = row.get(3)?;
        let turn = codec::turn_from_sql(&state, row.get(2)?, reason.as_deref())?;
        Ok((ParticipantId::new(codec::id(row.get(0)?)?), turn))
    })
}

/// Open turns, oldest first. No `ORDER BY` in SQL: with it SQLite scans every turn ever opened
/// instead of the `turn_one_open` index; the few open ones are sorted here.
pub(crate) fn open_turns(conn: &Connection) -> Result<Vec<OpenTurn>, StoreError> {
    let query = "SELECT id, participant, agent_turn FROM turn WHERE state = 'open'";
    let mut turns = all(conn, query, [], open_turn)?;
    turns.sort_by_key(OpenTurn::id);
    Ok(turns)
}

pub(crate) fn open_turn_of(
    conn: &Connection,
    p: ParticipantId,
) -> Result<Option<OpenTurn>, StoreError> {
    let query =
        "SELECT id, participant, agent_turn FROM turn WHERE state = 'open' AND participant = ?1";
    first(conn, query, [sql(p.get())?], open_turn)
}

pub(crate) fn participant_of(
    conn: &Connection,
    p: ParticipantId,
) -> Result<Option<(TeamId, ParticipantKind)>, StoreError> {
    let query = "SELECT team, kind FROM participant WHERE id = ?1";
    first(conn, query, [sql(p.get())?], |row| {
        let kind: String = row.get(1)?;
        Ok((
            TeamId::new(codec::id(row.get(0)?)?),
            codec::kind_from_sql(&kind)?,
        ))
    })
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
            .prepare_cached("SELECT body FROM mail WHERE id = ?1")?
            .query_row([sql(id.get())?], |row| row.get(0))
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

    /// Every open turn, oldest first. On start the daemon ends each one unfinished
    /// (FEAT-002 design, "Mail lifecycle").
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
        let next: i64 = self
            .conn
            .prepare_cached("SELECT coalesce(max(id), 0) + 1 FROM turn")?
            .query_row([], |row| row.get(0))?;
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
        let query = "SELECT turn, outcome FROM delivery WHERE mail = ?1 ORDER BY seq";
        all(&self.conn, query, [sql(mail.get())?], |row| {
            let outcome: Option<String> = row.get(1)?;
            Ok(Delivery {
                turn: TurnId::new(codec::id(row.get(0)?)?),
                outcome: outcome
                    .as_deref()
                    .map(codec::delivery_outcome_from_sql)
                    .transpose()?,
            })
        })
    }

    /// A team's record, oldest first.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn records(&self, team: TeamId) -> Result<Vec<RecordEntry>, StoreError> {
        let query = "SELECT participant, kind, detail, at FROM record WHERE team = ?1 ORDER BY id";
        all(&self.conn, query, [sql(team.get())?], |row| {
            let participant: Option<i64> = row.get(0)?;
            let kind: String = row.get(1)?;
            Ok(RecordEntry {
                participant: participant
                    .map(codec::id)
                    .transpose()?
                    .map(ParticipantId::new),
                kind: codec::record_kind_from_sql(&kind)?,
                detail: row.get(2)?,
                at: row.get(3)?,
            })
        })
    }

    /// Every team, in the order they were founded.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn teams(&self) -> Result<Vec<Team>, StoreError> {
        all(
            &self.conn,
            "SELECT id, name, score FROM team ORDER BY id",
            [],
            |row| {
                Ok(Team {
                    id: TeamId::new(codec::id(row.get(0)?)?),
                    name: row.get(1)?,
                    score: row.get(2)?,
                })
            },
        )
    }

    /// The text of the score a team was founded from, if the team exists.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn score_text(&self, team: TeamId) -> Result<Option<String>, StoreError> {
        let query = "SELECT score_text FROM team WHERE id = ?1";
        first(&self.conn, query, [sql(team.get())?], |row| Ok(row.get(0)?))
    }

    /// Every participant of a team, in the order they joined.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn members(&self, team: TeamId) -> Result<Vec<Member>, StoreError> {
        let query = "SELECT id, role, kind, started_by FROM participant
                     WHERE team = ?1 ORDER BY id";
        all(&self.conn, query, [sql(team.get())?], |row| {
            let kind: String = row.get(2)?;
            Ok(Member {
                id: ParticipantId::new(codec::id(row.get(0)?)?),
                role: role_name(&row.get::<_, String>(1)?)?,
                kind: codec::kind_from_sql(&kind)?,
                started_by: participant_id(row.get(3)?)?,
            })
        })
    }

    /// The worker `id`, if there is one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn worker(&self, id: ParticipantId) -> Result<Option<Worker>, StoreError> {
        let query = format!("{WORKER} AND p.id = ?2");
        let worker = codec::kind_to_sql(ParticipantKind::Worker);
        first(&self.conn, &query, (worker, sql(id.get())?), worker_row)
    }

    /// Every worker whose process was recorded as running.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn running_workers(&self) -> Result<Vec<Worker>, StoreError> {
        let query = format!("{WORKER} AND p.pid IS NOT NULL ORDER BY p.id");
        let worker = codec::kind_to_sql(ParticipantKind::Worker);
        all(&self.conn, &query, [worker], worker_row)
    }

    /// The mails offered in `turn`, oldest first, with their senders and text.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn offered_mails(&self, turn: TurnId) -> Result<Vec<OfferedMail>, StoreError> {
        let query = "SELECT m.id, m.sender, s.role, m.redelivered, m.body
                     FROM mail m JOIN participant s ON s.id = m.sender
                     WHERE m.turn = ?1 AND m.state = 'offered' ORDER BY m.id";
        all(&self.conn, query, [sql(turn.get())?], |row| {
            Ok(OfferedMail {
                mail: MailId::new(codec::id(row.get(0)?)?),
                from: ParticipantId::new(codec::id(row.get(1)?)?),
                from_role: role_name(&row.get::<_, String>(2)?)?,
                redelivered: row.get(3)?,
                body: Body::new(row.get::<_, String>(4)?),
            })
        })
    }

    /// The mail pending for the Human in every team, oldest first. It is read through the
    /// index of pending mail, and changes nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn human_mail(&self) -> Result<Vec<HumanMail>, StoreError> {
        let query = "SELECT t.name, m.id, m.sender, s.role, m.body
                     FROM participant h
                     JOIN mail m ON m.recipient = h.id AND m.state = 'recorded'
                     JOIN participant s ON s.id = m.sender
                     JOIN team t ON t.id = h.team
                     WHERE h.kind = ?1 ORDER BY m.id";
        let human = codec::kind_to_sql(ParticipantKind::Human);
        all(&self.conn, query, [human], |row| {
            Ok(HumanMail {
                team: row.get(0)?,
                mail: MailId::new(codec::id(row.get(1)?)?),
                from: ParticipantId::new(codec::id(row.get(2)?)?),
                from_role: role_name(&row.get::<_, String>(3)?)?,
                body: Body::new(row.get::<_, String>(4)?),
            })
        })
    }

    /// The Human's participant in each team, in the order the teams were founded.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn human_memberships(&self) -> Result<Vec<Membership>, StoreError> {
        let query = "SELECT t.id, t.name, p.id FROM team t JOIN participant p ON p.team = t.id
                     WHERE p.kind = ?1 ORDER BY t.id";
        let human = codec::kind_to_sql(ParticipantKind::Human);
        all(&self.conn, query, [human], membership)
    }

    /// The worker whose credential has the SHA-256 hash `hash`, with its team.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn worker_by_credential(&self, hash: &[u8; 32]) -> Result<Option<Membership>, StoreError> {
        let query = "SELECT t.id, t.name, p.id FROM participant p JOIN team t ON p.team = t.id
                     WHERE p.credential_hash = ?1 AND p.kind = ?2";
        let worker = codec::kind_to_sql(ParticipantKind::Worker);
        first(&self.conn, query, (&hash[..], worker), membership)
    }

    /// The SHA-256 hash of the Human's credential, once one was written.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn human_credential_hash(&self) -> Result<Option<[u8; 32]>, StoreError> {
        let query = "SELECT credential_hash FROM human WHERE id = 1";
        first(&self.conn, query, [], |row| {
            let bytes: Vec<u8> = row.get(0)?;
            <[u8; 32]>::try_from(bytes)
                .map_err(|_| StoreError::Corrupt("a credential hash is not 32 bytes".into()))
        })
    }
}
