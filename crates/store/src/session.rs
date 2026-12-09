//! Attended sessions (FEAT-003 design, "Attending"): their registration, the participant each
//! attends, and their end. A change of attendance is one transaction with the batches that end
//! the turns it leaves behind, and is refused if any turn stays open for a session that no
//! longer attends its participant ([`Refused::OpenTurnLeft`](descant_domain::batch::Refused)).
//! Each of those batches must end, unfinished because the session left, a turn still open for
//! a session that stops attending: a takeover or a session's end never completes the turn it
//! leaves behind, nor ends any other (`Refused::NotLeftBehind`).

use descant_domain::authorize::Membership;
use descant_domain::batch::Batch;
use descant_domain::ids::{ParticipantId, ParticipantKind, SessionId, TeamId};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::codec::{self, sql};
use crate::{Process, RecordKind, Store, StoreError, read, write};

/// A session to register, as the agent named it.
#[derive(Debug, Clone, Copy)]
pub struct NewSession<'a> {
    /// `claude-code`, `codex` or `pi`.
    pub agent: &'a str,
    /// The agent's own session id; `None` for a Claude Code session named by its process only.
    pub agent_session: Option<&'a str>,
    /// The session's process, for Claude Code and pi.
    pub process: Option<Process>,
    /// The session's working directory.
    pub directory: &'a str,
    /// `CODEX_HOME` the session's hooks ran under, for Codex.
    pub codex_home: Option<&'a str>,
}

/// A registered session as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// Its id.
    pub id: SessionId,
    /// `claude-code`, `codex` or `pi`.
    pub agent: String,
    /// The agent's own session id, once known.
    pub agent_session: Option<String>,
    /// Its process, for Claude Code and pi.
    pub process: Option<Process>,
    /// Its working directory.
    pub directory: String,
    /// `CODEX_HOME`, for Codex.
    pub codex_home: Option<String>,
    /// When it registered, in seconds since the Unix epoch.
    pub registered_at: i64,
    /// When and why it ended; `None` while it is open.
    pub ended: Option<(i64, String)>,
    /// The Human's participant it attends, if any.
    pub attends: Option<ParticipantId>,
    /// The team a newer session took its place in, while it attends nothing since.
    pub replaced_in: Option<String>,
}

impl Store {
    /// Registers a session, open and attending nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], also when an open session of the agent has this session id or
    /// the values break the table's checks.
    pub fn register_session(&mut self, new: &NewSession<'_>) -> Result<SessionId, StoreError> {
        insert(&self.conn, new)
    }

    /// Makes `session` attend `participant`, a Human's participant, or nothing. In one
    /// transaction it applies `ending`, the batches that end the turns this change leaves behind
    /// (the session's own in the team it leaves, and the open turn of a session it replaces),
    /// stops the session attending what it attended, and takes the participant from the session
    /// attending it, if another. Returns that replaced session.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoOpenSession`] when the session is unknown or ended;
    /// [`StoreError::NotHuman`] when the participant is not a Human's; [`StoreError::TeamClosed`]
    /// when its team is closed; [`StoreError::Refused`] when a batch is refused, or a turn would
    /// stay open for a session that no longer attends its participant. Nothing changes then.
    pub fn attend(
        &mut self,
        session: SessionId,
        participant: Option<ParticipantId>,
        ending: &[Batch],
    ) -> Result<Option<SessionId>, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let replaced = attend_in(&tx, session, participant, ending)?;
        tx.commit()?;
        Ok(replaced)
    }

    /// Registers `new`, the session its process runs now in `earlier`'s place (Claude Code's
    /// `/clear`, pi's `/new`), and in the same transaction makes it attend what `earlier`
    /// attended, applies `ending` as [`Store::attend`] does, and ends `earlier`.
    ///
    /// # Errors
    ///
    /// As [`Store::register_session`] and [`Store::attend`].
    pub fn succeed(
        &mut self,
        earlier: SessionId,
        new: &NewSession<'_>,
        ending: &[Batch],
    ) -> Result<SessionId, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        open_session(&tx, earlier)?;
        let session = insert(&tx, new)?;
        match attended(&tx, earlier)? {
            Some(p) => {
                attend_in(&tx, session, Some(p), ending)?;
            }
            // Nothing is left behind, so no batch belongs here.
            None => end_turns(&tx, ending, &[])?,
        }
        end_in(&tx, earlier, SUCCEEDED, &[])?;
        tx.commit()?;
        Ok(session)
    }

    /// Ends `session` for `why`: it stops attending, in one transaction with `ending`, the
    /// batches that end its open turn. `why` goes to the team's record: words of Descant's, never
    /// a caller's.
    ///
    /// # Errors
    ///
    /// As [`Store::attend`].
    pub fn end_session(
        &mut self,
        session: SessionId,
        why: &str,
        ending: &[Batch],
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        end_in(&tx, session, why, ending)?;
        tx.commit()?;
        Ok(())
    }

    /// A session, if registered.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] for an unreadable row; [`StoreError::Database`].
    pub fn session(&self, id: SessionId) -> Result<Option<Session>, StoreError> {
        self.conn
            .prepare_cached(
                "SELECT s.agent, s.agent_session, s.pid, s.pid_start, s.pid_boot, s.directory,
                        s.codex_home, s.registered_at, s.ended_at, s.ended_why, p.id, t.name
                 FROM session s LEFT JOIN participant p ON p.attended_by = s.id
                 LEFT JOIN team t ON t.id = s.replaced_in
                 WHERE s.id = ?1",
            )?
            .query_and_then([sql(id.get())?], |row| -> Result<Session, StoreError> {
                let pid: Option<u32> = row.get(2)?;
                let start: Option<i64> = row.get(3)?;
                let boot: Option<String> = row.get(4)?;
                let process = match (pid, start, boot) {
                    (Some(pid), Some(start), Some(boot)) => Some(Process {
                        pid,
                        start: codec::id(start)?,
                        boot: u128::from_str_radix(&boot, 16)
                            .map_err(|_| StoreError::Corrupt(format!("boot id {boot:?}")))?,
                    }),
                    _ => None,
                };
                let ended_at: Option<i64> = row.get(8)?;
                let ended_why: Option<String> = row.get(9)?;
                let attends: Option<i64> = row.get(10)?;
                Ok(Session {
                    id,
                    agent: row.get(0)?,
                    agent_session: row.get(1)?,
                    process,
                    directory: row.get(5)?,
                    codex_home: row.get(6)?,
                    registered_at: row.get(7)?,
                    ended: ended_at.zip(ended_why),
                    attends: attends.map(codec::id).transpose()?.map(ParticipantId::new),
                    replaced_in: row.get(11)?,
                })
            })?
            .next()
            .transpose()
    }

    /// The open session of `agent` with the agent's session id `agent_session`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn open_session(
        &self,
        agent: &str,
        agent_session: &str,
    ) -> Result<Option<SessionId>, StoreError> {
        let found: Option<i64> = self
            .conn
            .prepare_cached(
                "SELECT id FROM session
                 WHERE agent = ?1 AND agent_session = ?2 AND ended_at IS NULL",
            )?
            .query_row((agent, agent_session), |row| row.get(0))
            .optional()?;
        Ok(found.map(codec::id).transpose()?.map(SessionId::new))
    }

    /// The newest open session of `agent` running in `process`, with its agent session id if
    /// known: a Claude Code or pi process runs one session at a time, and a newer one there
    /// replaces the older (`/clear`, `/new`).
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn session_of_process(
        &self,
        agent: &str,
        process: Process,
    ) -> Result<Option<(SessionId, Option<String>)>, StoreError> {
        let found: Option<(i64, Option<String>)> = self
            .conn
            .prepare_cached(
                "SELECT id, agent_session FROM session
                 WHERE agent = ?1 AND pid = ?2 AND pid_start = ?3 AND pid_boot = ?4
                   AND ended_at IS NULL
                 ORDER BY id DESC LIMIT 1",
            )?
            .query_row(
                (
                    agent,
                    process.pid,
                    sql(process.start)?,
                    format!("{:032x}", process.boot),
                ),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        found
            .map(|(id, agent_session)| Ok((SessionId::new(codec::id(id)?), agent_session)))
            .transpose()
    }

    /// Joins `other`, an open session of `process`, to `session`, named by its session id alone
    /// so far, once a call carries both: in one transaction `session` gets `process`, attends
    /// what `other` attended if it attends nothing, and `other` ends, as `how` says. `ending`
    /// ends `other`'s open turn, as [`Store::attend`] takes it.
    ///
    /// # Errors
    ///
    /// As [`Store::attend`].
    pub fn join_sessions(
        &mut self,
        session: SessionId,
        process: Process,
        other: SessionId,
        how: Joined,
        ending: &[Batch],
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        open_session(&tx, session)?;
        open_session(&tx, other)?;
        set_process(&tx, session, process)?;
        let why = match how {
            Joined::Same => format!("it was session {}, named by its process", session.get()),
            Joined::Succeeded => SUCCEEDED.to_owned(),
        };
        match (attended(&tx, session)?, attended(&tx, other)?) {
            (None, Some(p)) => {
                attend_in(&tx, session, Some(p), ending)?;
                end_in(&tx, other, &why, &[])?;
            }
            _ => end_in(&tx, other, &why, ending)?,
        }
        tx.commit()?;
        Ok(())
    }

    /// The process of the newest session of `agent` named `agent_session` that ended because a
    /// new session started in its process ([`Store::succeed`]), if it is the newest of that name.
    /// A call naming it from that process, while the process runs, is a late call of that
    /// session, not a new one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], [`StoreError::Corrupt`].
    pub fn succeeded_in(
        &self,
        agent: &str,
        agent_session: &str,
    ) -> Result<Option<Process>, StoreError> {
        let found: Option<(i64, Option<String>)> = self
            .conn
            .prepare_cached(
                "SELECT id, ended_why FROM session WHERE agent = ?1 AND agent_session = ?2
                 ORDER BY id DESC LIMIT 1",
            )?
            .query_row((agent, agent_session), |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((id, Some(why))) = found else {
            return Ok(None);
        };
        if why != SUCCEEDED {
            return Ok(None);
        }
        Ok(self
            .session(SessionId::new(codec::id(id)?))?
            .and_then(|s| s.process))
    }

    /// Every open session named by a process, with that process.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], [`StoreError::Corrupt`].
    pub fn open_sessions_with_process(&self) -> Result<Vec<(SessionId, Process)>, StoreError> {
        let ids: Vec<i64> = self
            .conn
            .prepare_cached(
                "SELECT id FROM session WHERE ended_at IS NULL AND pid IS NOT NULL ORDER BY id",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let mut open = Vec::new();
        for id in ids {
            let id = SessionId::new(codec::id(id)?);
            if let Some(process) = self.session(id)?.and_then(|s| s.process) {
                open.push((id, process));
            }
        }
        Ok(open)
    }

    /// Gives an open session named by its session id alone its process, once a call carries
    /// both; a session that has a process keeps it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn set_session_process(
        &mut self,
        session: SessionId,
        process: Process,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE session SET pid = ?2, pid_start = ?3, pid_boot = ?4
             WHERE id = ?1 AND pid IS NULL AND ended_at IS NULL",
            (
                sql(session.get())?,
                process.pid,
                sql(process.start)?,
                format!("{:032x}", process.boot),
            ),
        )?;
        Ok(())
    }

    /// Gives an open session named by its process alone its agent session id, once a hook
    /// carries both.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoOpenSession`] when the session is not open or has an id already;
    /// [`StoreError::Database`].
    pub fn set_agent_session(
        &mut self,
        session: SessionId,
        agent_session: &str,
    ) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE session SET agent_session = ?2
             WHERE id = ?1 AND agent_session IS NULL AND ended_at IS NULL",
            (sql(session.get())?, agent_session),
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(StoreError::NoOpenSession(session))
        }
    }

    /// The Human's membership `session` attends, if any: the team, its name, the participant,
    /// and whether it is closed.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn attended_membership(
        &self,
        session: SessionId,
    ) -> Result<Option<Membership>, StoreError> {
        self.conn
            .prepare_cached(
                "SELECT t.id, t.name, p.id, t.closed_at IS NOT NULL
                 FROM participant p JOIN team t ON t.id = p.team WHERE p.attended_by = ?1",
            )?
            .query_and_then(
                [sql(session.get())?],
                |row| -> Result<Membership, StoreError> {
                    Ok(Membership {
                        team: TeamId::new(codec::id(row.get(0)?)?),
                        name: row.get(1)?,
                        participant: ParticipantId::new(codec::id(row.get(2)?)?),
                        closed: row.get(3)?,
                    })
                },
            )?
            .next()
            .transpose()
    }

    /// The session attending `participant`, if any.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn attended_by(&self, participant: ParticipantId) -> Result<Option<SessionId>, StoreError> {
        read::attended_by(&self.conn, participant)
    }

    /// The session a turn was opened for; `None` for a worker's turn or an unknown one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn turn_session(
        &self,
        turn: descant_domain::ids::TurnId,
    ) -> Result<Option<SessionId>, StoreError> {
        read::turn_session(&self.conn, turn)
    }
}

fn open_session(conn: &Connection, session: SessionId) -> Result<(), StoreError> {
    let open: Option<bool> = conn
        .prepare_cached("SELECT ended_at IS NULL FROM session WHERE id = ?1")?
        .query_row([sql(session.get())?], |row| row.get(0))
        .optional()?;
    if open == Some(true) {
        Ok(())
    } else {
        Err(StoreError::NoOpenSession(session))
    }
}

fn agent_of(conn: &Connection, session: SessionId) -> Result<String, StoreError> {
    Ok(conn
        .prepare_cached("SELECT agent FROM session WHERE id = ?1")?
        .query_row([sql(session.get())?], |row| row.get(0))?)
}

fn team_of(conn: &Connection, p: ParticipantId) -> Result<TeamId, StoreError> {
    let team: i64 = conn
        .prepare_cached("SELECT team FROM participant WHERE id = ?1")?
        .query_row([sql(p.get())?], |row| row.get(0))?;
    Ok(TeamId::new(codec::id(team)?))
}

/// Appends `detail` to the record of `p`'s team, about `p`, as attendance.
fn record(conn: &Connection, p: ParticipantId, detail: &str) -> Result<(), StoreError> {
    record_kind(conn, p, RecordKind::Attendance, detail)
}

fn record_kind(
    conn: &Connection,
    p: ParticipantId,
    kind: RecordKind,
    detail: &str,
) -> Result<(), StoreError> {
    let team = team_of(conn, p)?;
    conn.prepare_cached(
        "INSERT INTO record (team, participant, kind, detail) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute((
        sql(team.get())?,
        sql(p.get())?,
        codec::record_kind_to_sql(kind),
        detail,
    ))?;
    Ok(())
}

fn team_closed(conn: &Connection, p: ParticipantId) -> Result<bool, StoreError> {
    Ok(conn
        .prepare_cached(
            "SELECT t.closed_at IS NOT NULL FROM participant p JOIN team t ON t.id = p.team
             WHERE p.id = ?1",
        )?
        .query_row([sql(p.get())?], |row| row.get(0))
        .optional()?
        .unwrap_or(false))
}

/// [`Store::attend`] within `tx`.
fn attend_in(
    tx: &Connection,
    session: SessionId,
    participant: Option<ParticipantId>,
    ending: &[Batch],
) -> Result<Option<SessionId>, StoreError> {
    open_session(tx, session)?;
    if let Some(p) = participant {
        if !matches!(
            read::participant_of(tx, p)?,
            Some((_, ParticipantKind::Human))
        ) {
            return Err(StoreError::NotHuman(p));
        }
        if team_closed(tx, p)? {
            return Err(StoreError::TeamClosed);
        }
    }
    let replaced = match participant {
        Some(p) => read::attended_by(tx, p)?.filter(|other| *other != session),
        None => None,
    };
    // The sessions that stop attending something: this one, unless it attends `participant`
    // already, and the one it replaces.
    let current = attended(tx, session)?;
    let moves = current.is_some() && current != participant;
    let leaving: Vec<SessionId> = moves
        .then_some(session)
        .into_iter()
        .chain(replaced)
        .collect();
    end_turns(tx, ending, &leaving)?;
    let s = sql(session.get())?;
    let agent = agent_of(tx, session)?;
    if moves && let Some(left) = current {
        let why = if participant.is_some() {
            "it attends another team"
        } else {
            "it left"
        };
        record(
            tx,
            left,
            &format!(
                "session {} ({agent}) stopped attending: {why}",
                session.get()
            ),
        )?;
    }
    tx.execute(
        "UPDATE participant SET attended_by = NULL WHERE attended_by = ?1",
        [s],
    )?;
    if let Some(p) = participant {
        if let Some(other) = replaced {
            let team = team_of(tx, p)?;
            tx.execute(
                "UPDATE session SET replaced_in = ?2 WHERE id = ?1",
                (sql(other.get())?, sql(team.get())?),
            )?;
            let theirs = agent_of(tx, other)?;
            record(
                tx,
                p,
                &format!(
                    "session {} ({theirs}) was replaced by session {} ({agent})",
                    other.get(),
                    session.get()
                ),
            )?;
        }
        tx.execute(
            "UPDATE participant SET attended_by = ?2 WHERE id = ?1",
            (sql(p.get())?, s),
        )?;
        if current != participant {
            record(
                tx,
                p,
                &format!("session {} ({agent}) attends", session.get()),
            )?;
        }
    }
    tx.execute("UPDATE session SET replaced_in = NULL WHERE id = ?1", [s])?;
    write::attendance_holds(tx)?;
    Ok(replaced)
}

/// [`Store::end_session`] within `tx`.
fn end_in(
    tx: &Connection,
    session: SessionId,
    why: &str,
    ending: &[Batch],
) -> Result<(), StoreError> {
    open_session(tx, session)?;
    end_turns(tx, ending, &[session])?;
    let s = sql(session.get())?;
    if let Some(p) = attended(tx, session)? {
        let agent = agent_of(tx, session)?;
        record(
            tx,
            p,
            &format!("session {} ({agent}) ended: {why}", session.get()),
        )?;
    }
    tx.execute(
        "UPDATE participant SET attended_by = NULL WHERE attended_by = ?1",
        [s],
    )?;
    tx.execute(
        "UPDATE session SET ended_at = unixepoch(), ended_why = ?2 WHERE id = ?1",
        (s, why),
    )?;
    write::attendance_holds(tx)?;
    Ok(())
}

/// Applies `ending`, each batch ending a turn of one of `leaving`, and records each turn's end
/// in its team's record.
fn end_turns(tx: &Connection, ending: &[Batch], leaving: &[SessionId]) -> Result<(), StoreError> {
    for batch in ending {
        write::left_behind(tx, batch, leaving)?;
        write::apply(tx, batch)?;
        if let Some(turn) = batch.turn() {
            record_kind(
                tx,
                turn.participant(),
                RecordKind::Abandoned,
                &format!(
                    "turn {} ended unfinished: the session it was opened for stopped attending; \
                     its mail is offered again",
                    turn.turn().get()
                ),
            )?;
        }
    }
    Ok(())
}

/// The participant `session` attends, if any.
fn attended(conn: &Connection, session: SessionId) -> Result<Option<ParticipantId>, StoreError> {
    let p: Option<i64> = conn
        .prepare_cached("SELECT id FROM participant WHERE attended_by = ?1")?
        .query_row([sql(session.get())?], |row| row.get(0))
        .optional()?;
    Ok(p.map(codec::id).transpose()?.map(ParticipantId::new))
}

fn insert(conn: &Connection, new: &NewSession<'_>) -> Result<SessionId, StoreError> {
    conn.execute(
        "INSERT INTO session (agent, agent_session, pid, pid_start, pid_boot, directory,
                              codex_home, registered_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, unixepoch())",
        (
            new.agent,
            new.agent_session,
            new.process.map(|p| p.pid),
            new.process.map(|p| sql(p.start)).transpose()?,
            new.process.map(|p| format!("{:032x}", p.boot)),
            new.directory,
            new.codex_home,
        ),
    )?;
    Ok(SessionId::new(codec::id(conn.last_insert_rowid())?))
}

/// How [`Store::join_sessions`] joins a session of a process to the session a call names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joined {
    /// It was the same session, named by its process alone.
    Same,
    /// It was the session the process ran before, as [`Store::succeed`] takes.
    Succeeded,
}

/// Why a session ended that a new session in its process succeeded ([`Store::succeed`]).
const SUCCEEDED: &str = "a new session started in its process";

fn set_process(conn: &Connection, session: SessionId, process: Process) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE session SET pid = ?2, pid_start = ?3, pid_boot = ?4
         WHERE id = ?1 AND pid IS NULL AND ended_at IS NULL",
        (
            sql(session.get())?,
            process.pid,
            sql(process.start)?,
            format!("{:032x}", process.boot),
        ),
    )?;
    Ok(())
}
