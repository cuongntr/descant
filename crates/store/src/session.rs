//! Attended sessions (FEAT-003 design, "Attending"): their registration, the participant each
//! attends, and their end. A change of attendance is one transaction with the batches that end
//! the turns it leaves behind, and is refused if any turn stays open for a session that no
//! longer attends its participant ([`Refused::OpenTurnLeft`](descant_domain::batch::Refused)).
//! Each of those batches must end, unfinished because the session left, a turn still open for
//! a session that stops attending: a takeover or a session's end never completes the turn it
//! leaves behind, nor ends any other (`Refused::NotLeftBehind`).

use descant_domain::batch::Batch;
use descant_domain::ids::{ParticipantId, ParticipantKind, SessionId};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::codec::{self, sql};
use crate::{Process, Store, StoreError, read, write};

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
}

impl Store {
    /// Registers a session, open and attending nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], also when an open session of the agent has this session id or
    /// the values break the table's checks.
    pub fn register_session(&mut self, new: &NewSession<'_>) -> Result<SessionId, StoreError> {
        self.conn.execute(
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
        Ok(SessionId::new(codec::id(self.conn.last_insert_rowid())?))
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
        open_session(&tx, session)?;
        if let Some(p) = participant {
            if !matches!(
                read::participant_of(&tx, p)?,
                Some((_, ParticipantKind::Human))
            ) {
                return Err(StoreError::NotHuman(p));
            }
            if team_closed(&tx, p)? {
                return Err(StoreError::TeamClosed);
            }
        }
        let replaced = match participant {
            Some(p) => read::attended_by(&tx, p)?.filter(|other| *other != session),
            None => None,
        };
        // The sessions that stop attending something: this one, unless it attends `participant`
        // already, and the one it replaces.
        let current: Option<i64> = tx
            .prepare_cached("SELECT id FROM participant WHERE attended_by = ?1")?
            .query_row([sql(session.get())?], |row| row.get(0))
            .optional()?;
        let current = current.map(codec::id).transpose()?.map(ParticipantId::new);
        let moves = current.is_some() && current != participant;
        let leaving: Vec<SessionId> = moves
            .then_some(session)
            .into_iter()
            .chain(replaced)
            .collect();
        for batch in ending {
            write::left_behind(&tx, batch, &leaving)?;
            write::apply(&tx, batch)?;
        }
        let s = sql(session.get())?;
        tx.execute(
            "UPDATE participant SET attended_by = NULL WHERE attended_by = ?1",
            [s],
        )?;
        if let Some(p) = participant {
            tx.execute(
                "UPDATE participant SET attended_by = ?2 WHERE id = ?1",
                (sql(p.get())?, s),
            )?;
        }
        write::attendance_holds(&tx)?;
        tx.commit()?;
        Ok(replaced)
    }

    /// Ends `session` for `why`: it stops attending, in one transaction with `ending`, the
    /// batches that end its open turn.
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
        open_session(&tx, session)?;
        for batch in ending {
            write::left_behind(&tx, batch, &[session])?;
            write::apply(&tx, batch)?;
        }
        let s = sql(session.get())?;
        tx.execute(
            "UPDATE participant SET attended_by = NULL WHERE attended_by = ?1",
            [s],
        )?;
        tx.execute(
            "UPDATE session SET ended_at = unixepoch(), ended_why = ?2 WHERE id = ?1",
            (s, why),
        )?;
        write::attendance_holds(&tx)?;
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
                        s.codex_home, s.registered_at, s.ended_at, s.ended_why, p.id
                 FROM session s LEFT JOIN participant p ON p.attended_by = s.id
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
                })
            })?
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
