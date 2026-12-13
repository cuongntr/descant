//! Reads. Everything comes back as plain `domain` values or rows, which cannot be written back.
//!
//! The queries the waiting view and status depend on read through the partial indexes of open
//! states (`mail_pending`, `mail_offered`, `turn_one_open`), so history does not slow them.

use descant_domain::authorize::{Member, Membership};
use descant_domain::batch::{MailRow, TurnRow};
use descant_domain::ids::{
    AgentTurnId, MailId, ParticipantId, ParticipantKind, SessionId, TeamId, TurnId,
};
use descant_domain::mail::{Body, Label, Mail, MailState};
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
    /// Whether it was closed.
    pub closed: bool,
}

/// A participant of a team, as `status` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Participant {
    pub id: ParticipantId,
    pub role: RoleName,
    pub kind: ParticipantKind,
    /// The agent's name, for a worker.
    pub agent: Option<String>,
    /// Its isolation level, for a worker.
    pub isolation: Option<String>,
    /// The participant that started it; `None` for the Human.
    pub started_by: Option<ParticipantId>,
    /// Whether a process of it is recorded.
    pub process: bool,
    /// Why it last stopped, if it did.
    pub stopped_why: Option<String>,
    /// Its retries since its last completed turn, when it is held after failed turns.
    pub held: Option<u32>,
}

/// Where a mail not yet acknowledged is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenState {
    /// Recorded, and not offered.
    Recorded,
    /// Offered in this open turn.
    Offered(TurnId),
}

/// A mail not yet acknowledged, without its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenMail {
    pub id: MailId,
    pub sender: ParticipantId,
    pub recipient: ParticipantId,
    pub state: OpenState,
    pub redelivered: bool,
    pub label: Label,
}

/// What `status` shows of an open team, read through the indexes of open states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamView {
    /// Every participant, in the order they joined.
    pub participants: Vec<Participant>,
    /// Every mail not yet acknowledged, oldest first; of the mail to the Human, which no turn
    /// acknowledges in Phase 1, only the latest [`LATEST_HUMAN_MAIL`].
    pub mail: Vec<OpenMail>,
    /// Whether older mail to the Human, unread, is left out; `inbox` shows it all.
    pub older_human_mail: bool,
    /// Each open turn, with its worker.
    pub open_turns: Vec<(ParticipantId, TurnId)>,
    /// The latest refusals, of calls and of agents' tools, newest first.
    pub refusals: Vec<RecordEntry>,
}

/// One mail of a team in any state, without its text, as the terminal view lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MailEntry {
    pub id: MailId,
    pub sender: ParticipantId,
    pub recipient: ParticipantId,
    /// Recorded, offered or acknowledged.
    pub state: MailState,
    /// It was offered before in a turn that did not complete.
    pub redelivered: bool,
    pub label: Label,
}

/// A page of a team's mail, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailPage {
    /// At most [`MAIL_PAGE`] mails.
    pub mails: Vec<MailEntry>,
    /// Whether the team has mail older than the last of `mails`.
    pub older: bool,
}

/// How many mails a page of a team's mail holds: the terminal view's latest 50 (AC-015).
pub const MAIL_PAGE: u32 = 50;

/// How many refusals `status` shows for a team.
pub const LATEST_REFUSALS: u32 = 20;

/// How many of the Human's unread mails `status` shows for a team.
pub const LATEST_HUMAN_MAIL: u32 = 20;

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
    /// The agent and model the Human named at its start; `None` when `config.toml` decides.
    pub chosen: Option<Chosen>,
}

/// The agent and model the Human named for a worker when starting it (FEAT-002/WP-026).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    /// The agent's name, as `config.toml` would give it.
    pub agent: String,
    /// The model; `None` for the agent's own default.
    pub model: Option<String>,
}

/// A mail offered in a turn, with what the worker is given of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedMail {
    pub mail: MailId,
    pub from: ParticipantId,
    pub from_role: RoleName,
    pub redelivered: bool,
    pub body: Body,
    pub label: Label,
}

/// A mail to the Human, which stays pending: the Human has no turns to acknowledge it with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HumanMail {
    pub team: String,
    pub mail: MailId,
    pub from: ParticipantId,
    pub from_role: RoleName,
    pub body: Body,
    pub label: Label,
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
                             p.pid_boot, t.directory, p.chosen_agent, p.chosen_model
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
        chosen: match row.get::<_, Option<String>>(9)? {
            Some(agent) => Some(Chosen {
                agent,
                model: row.get(10)?,
            }),
            None => None,
        },
    })
}

fn role_name(text: &str) -> Result<RoleName, StoreError> {
    RoleName::new(text).ok_or_else(|| StoreError::Corrupt(format!("role name {text:?}")))
}

fn participant_id(value: Option<i64>) -> Result<Option<ParticipantId>, StoreError> {
    Ok(value.map(codec::id).transpose()?.map(ParticipantId::new))
}

/// Runs a query and decodes every row, stopping at the first error.
pub(crate) fn all<T>(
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
pub(crate) fn first<T>(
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

/// Reads `team id, team name, participant id, team closed`.
fn membership(row: &Row<'_>) -> Result<Membership, StoreError> {
    Ok(Membership {
        team: TeamId::new(codec::id(row.get(0)?)?),
        name: row.get(1)?,
        participant: ParticipantId::new(codec::id(row.get(2)?)?),
        closed: row.get(3)?,
    })
}

pub(crate) fn workers_of(
    conn: &Connection,
    team: TeamId,
) -> Result<Vec<ParticipantId>, StoreError> {
    let query = "SELECT id FROM participant WHERE team = ?1 AND kind = ?2 ORDER BY id";
    let worker = codec::kind_to_sql(ParticipantKind::Worker);
    all(conn, query, (sql(team.get())?, worker), |row| {
        Ok(ParticipantId::new(codec::id(row.get(0)?)?))
    })
}

/// The mails of `team` not acknowledged, counted through the indexes of open states: pending
/// for one of its participants, or offered in one of their open turns.
pub(crate) fn unacknowledged_in(conn: &Connection, team: TeamId) -> Result<u64, StoreError> {
    let query = "SELECT (SELECT count(*) FROM participant p
                         JOIN mail m ON m.recipient = p.id AND m.state = 'recorded'
                         WHERE p.team = ?1)
                      + (SELECT count(*) FROM participant p
                         JOIN turn t ON t.participant = p.id AND t.state = 'open'
                         JOIN mail m ON m.turn = t.id AND m.state = 'offered'
                         WHERE p.team = ?1)";
    let count: i64 = conn
        .prepare_cached(query)?
        .query_row([sql(team.get())?], |row| row.get(0))?;
    codec::id(count)
}

fn record_entry(row: &Row<'_>) -> Result<RecordEntry, StoreError> {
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
    let session: Option<i64> = row.get(3)?;
    Ok(OpenTurn::restore_for(
        TurnId::new(codec::id(row.get(0)?)?),
        ParticipantId::new(codec::id(row.get(1)?)?),
        session.map(codec::id).transpose()?.map(SessionId::new),
        agent.map(AgentTurnId::new),
    ))
}

pub(crate) fn turn_session(conn: &Connection, id: TurnId) -> Result<Option<SessionId>, StoreError> {
    let query = "SELECT session FROM turn WHERE id = ?1";
    let found: Option<Option<i64>> = first(conn, query, [sql(id.get())?], |row| Ok(row.get(0)?))?;
    Ok(found
        .flatten()
        .map(codec::id)
        .transpose()?
        .map(SessionId::new))
}

pub(crate) fn attended_by(
    conn: &Connection,
    p: ParticipantId,
) -> Result<Option<SessionId>, StoreError> {
    let query = "SELECT attended_by FROM participant WHERE id = ?1";
    let found: Option<Option<i64>> = first(conn, query, [sql(p.get())?], |row| Ok(row.get(0)?))?;
    Ok(found
        .flatten()
        .map(codec::id)
        .transpose()?
        .map(SessionId::new))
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
    let query = "SELECT id, participant, agent_turn, session FROM turn WHERE state = 'open'";
    let mut turns = all(conn, query, [], open_turn)?;
    turns.sort_by_key(OpenTurn::id);
    Ok(turns)
}

pub(crate) fn open_turn_of(
    conn: &Connection,
    p: ParticipantId,
) -> Result<Option<OpenTurn>, StoreError> {
    let query = "SELECT id, participant, agent_turn, session FROM turn WHERE state = 'open' AND participant = ?1";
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

    /// The turn of `participant` bound to the agent's turn `agent_turn`, open or not, if any.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn turn_bound_to(
        &self,
        participant: ParticipantId,
        agent_turn: &str,
    ) -> Result<Option<TurnId>, StoreError> {
        let found: Option<i64> = self
            .conn
            .prepare_cached(
                "SELECT id FROM turn WHERE participant = ?1 AND agent_turn = ?2
                 ORDER BY id DESC LIMIT 1",
            )?
            .query_row((sql(participant.get())?, agent_turn), |row| row.get(0))
            .optional()?;
        Ok(found.map(codec::id).transpose()?.map(TurnId::new))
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
        all(&self.conn, query, [sql(team.get())?], record_entry)
    }

    /// The participants of a team, by its id as SQL, for [`Self::team_view`].
    fn view_participants(&self, id: i64) -> Result<Vec<Participant>, StoreError> {
        all(
            &self.conn,
            "SELECT id, role, kind, agent, isolation, started_by, pid IS NOT NULL, stopped_why,
                    held IS NOT NULL, retries
             FROM participant WHERE team = ?1 ORDER BY id",
            [id],
            |row| {
                let kind: String = row.get(2)?;
                Ok(Participant {
                    id: ParticipantId::new(codec::id(row.get(0)?)?),
                    role: role_name(&row.get::<_, String>(1)?)?,
                    kind: codec::kind_from_sql(&kind)?,
                    agent: row.get(3)?,
                    isolation: row.get(4)?,
                    started_by: participant_id(row.get(5)?)?,
                    process: row.get(6)?,
                    stopped_why: row.get(7)?,
                    held: if row.get::<_, bool>(8)? {
                        Some(
                            u32::try_from(row.get::<_, i64>(9)?).map_err(|_| {
                                StoreError::Corrupt("a participant's retries".into())
                            })?,
                        )
                    } else {
                        None
                    },
                })
            },
        )
    }

    /// What `status` shows of a team: its participants, its mail not yet acknowledged, its open
    /// turns and its latest refusals. Read through the indexes of open states and of refusals,
    /// so the time it takes does not grow with the team's history (REQ-036).
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn team_view(&self, team: TeamId) -> Result<TeamView, StoreError> {
        let id = sql(team.get())?;
        let participants = self.view_participants(id)?;
        let open_mail = |row: &Row<'_>, state: OpenState| -> Result<OpenMail, StoreError> {
            Ok(OpenMail {
                id: MailId::new(codec::id(row.get(0)?)?),
                sender: ParticipantId::new(codec::id(row.get(1)?)?),
                recipient: ParticipantId::new(codec::id(row.get(2)?)?),
                state,
                redelivered: row.get(3)?,
                label: codec::label(row.get(4)?, row.get(5)?)?,
            })
        };
        // Mail to a worker waits until it is offered, read for each worker through the index
        // of pending mail; mail to the Human stays recorded for good in Phase 1, so only its
        // latest is read, and whether there is older.
        let mut mail = Vec::new();
        for worker in participants
            .iter()
            .filter(|p| p.kind == ParticipantKind::Worker)
        {
            mail.extend(all(
                &self.conn,
                "SELECT id, sender, recipient, redelivered, kind, reply_to FROM mail
                 WHERE recipient = ?1 AND state = 'recorded'",
                [sql(worker.id.get())?],
                |row| open_mail(row, OpenState::Recorded),
            )?);
        }
        let mut older_human_mail = false;
        if let Some(human) = participants
            .iter()
            .find(|p| p.kind == ParticipantKind::Human)
        {
            let mut latest = all(
                &self.conn,
                "SELECT id, sender, recipient, redelivered, kind, reply_to FROM mail
                 WHERE recipient = ?1 AND state = 'recorded' ORDER BY id DESC LIMIT ?2",
                (sql(human.id.get())?, LATEST_HUMAN_MAIL + 1),
                |row| open_mail(row, OpenState::Recorded),
            )?;
            older_human_mail = latest.len() > LATEST_HUMAN_MAIL as usize;
            latest.truncate(LATEST_HUMAN_MAIL as usize);
            mail.extend(latest);
        }
        let open_turns = all(
            &self.conn,
            "SELECT t.participant, t.id FROM participant p
             JOIN turn t ON t.participant = p.id AND t.state = 'open' WHERE p.team = ?1",
            [id],
            |row| {
                Ok((
                    ParticipantId::new(codec::id(row.get(0)?)?),
                    TurnId::new(codec::id(row.get(1)?)?),
                ))
            },
        )?;
        for &(_, turn) in &open_turns {
            mail.extend(all(
                &self.conn,
                "SELECT id, sender, recipient, redelivered, kind, reply_to FROM mail
                 WHERE turn = ?1 AND state = 'offered'",
                [sql(turn.get())?],
                |row| open_mail(row, OpenState::Offered(turn)),
            )?);
        }
        mail.sort_by_key(|m| m.id);
        let refusals = all(
            &self.conn,
            // Named: without it SQLite takes `record_team` and sorts every entry of the team.
            "SELECT participant, kind, detail, at FROM record INDEXED BY record_refusal
             WHERE team = ?1 AND kind IN ('refusal', 'permission_denied')
             ORDER BY id DESC LIMIT ?2",
            (id, LATEST_REFUSALS),
            record_entry,
        )?;
        Ok(TeamView {
            participants,
            mail,
            older_human_mail,
            open_turns,
            refusals,
        })
    }

    /// A page of `team`'s mail in every state, newest first: the latest [`MAIL_PAGE`], or,
    /// with `before`, the [`MAIL_PAGE`] before that mail. Read through the index of each team's
    /// mail, so the time it takes grows with neither this team's history nor another's.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn mail_page(&self, team: TeamId, before: Option<MailId>) -> Result<MailPage, StoreError> {
        let before = match before {
            Some(mail) => sql(mail.get())?,
            None => i64::MAX,
        };
        // One more than a page, to learn whether there is older mail without counting it.
        let mut mails = all(
            &self.conn,
            // Named, so that a query SQLite would answer by scanning every team's mail fails
            // instead.
            "SELECT id, sender, recipient, state, turn, redelivered, kind, reply_to
             FROM mail INDEXED BY mail_team
             WHERE team = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3",
            (sql(team.get())?, before, MAIL_PAGE + 1),
            |row| {
                let state: String = row.get(3)?;
                let mail = codec::mail_from_sql(row.get(2)?, &state, row.get(4)?, row.get(5)?)?;
                Ok(MailEntry {
                    id: MailId::new(codec::id(row.get(0)?)?),
                    sender: ParticipantId::new(codec::id(row.get(1)?)?),
                    recipient: mail.recipient,
                    state: mail.state,
                    redelivered: mail.redelivered,
                    label: codec::label(row.get(6)?, row.get(7)?)?,
                })
            },
        )?;
        let older = mails.len() > MAIL_PAGE as usize;
        mails.truncate(MAIL_PAGE as usize);
        Ok(MailPage { mails, older })
    }

    /// Every team, closed ones included, in the order they were founded.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn teams(&self) -> Result<Vec<Team>, StoreError> {
        all(
            &self.conn,
            "SELECT id, name, score, closed_at IS NOT NULL FROM team ORDER BY id",
            [],
            |row| {
                Ok(Team {
                    id: TeamId::new(codec::id(row.get(0)?)?),
                    name: row.get(1)?,
                    score: row.get(2)?,
                    closed: row.get(3)?,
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

    /// The texts of the prompt files a team was founded with, as the JSON text kept with its
    /// score; `None` for a team founded without any, or no such team.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn team_prompts(&self, team: TeamId) -> Result<Option<String>, StoreError> {
        let query = "SELECT prompts FROM team WHERE id = ?1";
        Ok(first(&self.conn, query, [sql(team.get())?], |row| Ok(row.get(0)?))?.flatten())
    }

    /// Every participant of a team, in the order they joined.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn members(&self, team: TeamId) -> Result<Vec<Member>, StoreError> {
        let query = "SELECT id, role, kind, started_by, held IS NOT NULL, retries FROM participant
                     WHERE team = ?1 ORDER BY id";
        all(&self.conn, query, [sql(team.get())?], |row| {
            let kind: String = row.get(2)?;
            Ok(Member {
                id: ParticipantId::new(codec::id(row.get(0)?)?),
                role: role_name(&row.get::<_, String>(1)?)?,
                kind: codec::kind_from_sql(&kind)?,
                started_by: participant_id(row.get(3)?)?,
                held: row.get(4)?,
                retries: u32::try_from(row.get::<_, i64>(5)?)
                    .map_err(|_| StoreError::Corrupt("a participant's retries".into()))?,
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
        let query = "SELECT m.id, m.sender, s.role, m.redelivered, m.body, m.kind, m.reply_to
                     FROM mail m JOIN participant s ON s.id = m.sender
                     WHERE m.turn = ?1 AND m.state = 'offered' ORDER BY m.id";
        all(&self.conn, query, [sql(turn.get())?], |row| {
            Ok(OfferedMail {
                mail: MailId::new(codec::id(row.get(0)?)?),
                from: ParticipantId::new(codec::id(row.get(1)?)?),
                from_role: role_name(&row.get::<_, String>(2)?)?,
                redelivered: row.get(3)?,
                body: Body::new(row.get::<_, String>(4)?),
                label: codec::label(row.get(5)?, row.get(6)?)?,
            })
        })
    }

    /// The mail pending for the Human in every open team, oldest first. It is read through the
    /// index of pending mail, and changes nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn human_mail(&self) -> Result<Vec<HumanMail>, StoreError> {
        let query = "SELECT t.name, m.id, m.sender, s.role, m.body, m.kind, m.reply_to
                     FROM participant h
                     JOIN mail m ON m.recipient = h.id AND m.state = 'recorded'
                     JOIN participant s ON s.id = m.sender
                     JOIN team t ON t.id = h.team AND t.closed_at IS NULL
                     WHERE h.kind = ?1 ORDER BY m.id";
        let human = codec::kind_to_sql(ParticipantKind::Human);
        all(&self.conn, query, [human], |row| {
            Ok(HumanMail {
                team: row.get(0)?,
                mail: MailId::new(codec::id(row.get(1)?)?),
                from: ParticipantId::new(codec::id(row.get(2)?)?),
                from_role: role_name(&row.get::<_, String>(3)?)?,
                body: Body::new(row.get::<_, String>(4)?),
                label: codec::label(row.get(5)?, row.get(6)?)?,
            })
        })
    }

    /// The Human's participant in each team, closed ones included, in the order the teams were
    /// founded.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn human_memberships(&self) -> Result<Vec<Membership>, StoreError> {
        let query = "SELECT t.id, t.name, p.id, t.closed_at IS NOT NULL
                     FROM team t JOIN participant p ON p.team = t.id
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
        let query = "SELECT t.id, t.name, p.id, t.closed_at IS NOT NULL
                     FROM participant p JOIN team t ON p.team = t.id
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
