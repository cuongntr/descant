//! The SQLite store: schema, migrations, transactions; rows to and from domain types.
//!
//! One file per user, in WAL mode, written by one writer (D-003). A new mail is written only by
//! [`Store::send`], with the first row `domain` gives it (`MailRow::recorded`). Every later
//! change to mail or turns is written only by [`Store::apply`], from a [`Batch`] that `domain`
//! built, under the write rule of the FEAT-002 design ("The turn proof"): a batch is applied in
//! one transaction, all or nothing, and only if no [`Refused`] case holds. Everything read comes
//! back as plain `domain` values, which cannot be written back.
//!
//! Only this crate depends on `rusqlite` (`cargo xtask check-deps`), so no other crate can
//! write mail state with SQL.

mod codec;
mod error;
mod hold;
mod read;
mod schema;
mod session;
mod work;
mod write;

use std::fmt::Write as _;
use std::path::Path;

use descant_domain::batch::Batch;
use descant_domain::ids::{ClientId, MailId, ParticipantId, ParticipantKind, TeamId};
use descant_domain::mail::{Body, Label};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};

pub use descant_domain::batch::Refused;
pub use error::{DatabaseError, StoreError};
pub use hold::{Alert, Hold, HoldState};
pub use read::{
    Chosen, Delivery, DeliveryOutcome, HumanMail, LATEST_HUMAN_MAIL, LATEST_REFUSALS, MAIL_PAGE,
    MailEntry, MailPage, OfferedMail, OpenMail, OpenState, Participant, RecordEntry, Team,
    TeamView, Worker,
};
pub use schema::{Schema, Upgrade, VERSION};
pub use session::{Joined, NewSession, Session};
pub use work::{
    ASSIGNMENT_PAGE, AssignmentEntry, CONTESTED_SHOWN, CandidateEntry, EventEntry, NewAssignment,
    NewTeam, OpenWork, Run, RunEnd, RunEntry, WorkClosed, Write,
};

/// The state database.
#[derive(Debug)]
pub struct Store {
    conn: Connection,
}

/// A mail to record, as a participant sent it.
#[derive(Debug, Clone)]
pub struct NewMail {
    /// The team it is sent in.
    pub team: TeamId,
    /// Who sent it.
    pub sender: ParticipantId,
    /// Who it is for.
    pub recipient: ParticipantId,
    /// The sender's identifier for it, so that sending again does not record it twice.
    pub client_id: ClientId,
    /// Its text.
    pub body: Body,
    /// Its kind and the mail it replies to, as the sender gave them.
    pub label: Label,
}

/// What a send did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// The mail was recorded with this id.
    Recorded(MailId),
    /// The same mail was sent before with the same client identifier; this is its id.
    Repeated(MailId),
}

/// A running worker's process, as `supervisor` names it: pid, start time and boot id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub start: u64,
    pub boot: u128,
}

/// What closing a team left to do and to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    /// Every worker of the team, for the caller to stop.
    pub workers: Vec<ParticipantId>,
    /// How many of the team's mails are not acknowledged; they are kept, and nothing will
    /// acknowledge them.
    pub unacknowledged: u64,
    /// What closing did to the team's work.
    pub work: WorkClosed,
}

/// The team record's words for a closing.
fn closing_words(workers: usize, unacknowledged: u64, work: &WorkClosed) -> String {
    let mut words =
        format!("the team was closed; {workers} workers, {unacknowledged} mails not acknowledged");
    if *work != WorkClosed::default() {
        let _ = write!(
            words,
            "; {} assignments abandoned, {} leases released, {} queued verification runs \
             cancelled, {} running run ended",
            work.abandoned,
            work.released,
            work.cancelled,
            work.killed.len()
        );
    }
    words
}

/// What kind of entry the team record holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordKind {
    /// A call refused, with its code.
    Refusal,
    /// A worker started.
    Start,
    /// A worker stopped.
    Stop,
    /// An agent's end that named no open turn, and settled nothing.
    StrayEnd,
    /// A turn Descant ended itself, and why.
    Abandoned,
    /// A worker's agent was refused a tool that would have prompted.
    PermissionDenied,
    /// The Human closed the team.
    Close,
    /// An attended session began or stopped attending the team (FEAT-003).
    Attendance,
    /// A worker was held after failed turns of its provider (CHG-001).
    Held,
    /// A held worker was retried (CHG-001).
    Retry,
}

impl Store {
    /// Opens the database at `path`, creating it at [`VERSION`] if it does not exist, and
    /// bringing an older one to it.
    ///
    /// # Errors
    ///
    /// [`StoreError::NewerDatabase`] when the file was written by a newer Descant, before
    /// anything in it changes; [`StoreError::Database`] when SQLite fails.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::open_with(path, &Schema::shipped())
    }

    /// The upgrade [`Store::open_with`] would run on the file at `path`, without changing it:
    /// none when the file is new or at `schema`'s version. Before an upgrade, the daemon backs
    /// the file up ([`Store::back_up`]) and shows the downgrade notice.
    ///
    /// # Errors
    ///
    /// [`StoreError::NewerDatabase`] when the file was written by a newer Descant;
    /// [`StoreError::Database`] when SQLite fails.
    pub fn upgrade(path: &Path, schema: &Schema) -> Result<Option<Upgrade>, StoreError> {
        schema::upgrade(path, schema)
    }

    /// Copies the database at `path`, with what its WAL holds, into a new file `to` of mode
    /// 0600, leaving the database as it was. Nothing may write the database meanwhile: the
    /// daemon holds its lock.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backup`] when `to` exists or cannot be made; [`StoreError::Database`]
    /// when SQLite fails.
    pub fn back_up(path: &Path, to: &Path) -> Result<(), StoreError> {
        schema::back_up(path, to)
    }

    /// [`Store::open`] with `schema`'s migrations.
    ///
    /// # Errors
    ///
    /// As [`Store::open`].
    pub fn open_with(path: &Path, schema: &Schema) -> Result<Self, StoreError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        // Before the file is opened for writing: a newer file stays exactly as it was.
        schema::upgrade(path, schema)?;
        let mut conn = Connection::open_with_flags(path, flags)?;
        // FULL: a committed offer survives a power loss as well as a killed process, so no
        // batch is ever written to a worker without its turn on disk.
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        schema::migrate(&mut conn, schema)?;
        Ok(Self { conn })
    }

    /// Creates a team, by name, from the score named `score` whose text is `score_text`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], including when the name is taken.
    pub fn create_team(
        &mut self,
        name: &str,
        score: &str,
        score_text: &str,
        directory: &str,
    ) -> Result<TeamId, StoreError> {
        insert_team(&self.conn, name, score, score_text, directory)
    }

    /// Founds a team: creates it, with the directory its workers run in, and adds the Human as
    /// its participant in the founder's role, in one transaction.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], including when the name is taken; then nothing is written.
    pub fn found_team(
        &mut self,
        name: &str,
        score: &str,
        score_text: &str,
        founder: &str,
        directory: &str,
    ) -> Result<(TeamId, ParticipantId), StoreError> {
        self.found_team_with_prompts(name, score, score_text, None, founder, directory)
    }

    /// [`Store::found_team`], keeping with the score the texts of its prompt files, as JSON
    /// text (migration 7's `team.prompts`), in the same transaction.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], including when the name is taken; then nothing is written.
    pub fn found_team_with_prompts(
        &mut self,
        name: &str,
        score: &str,
        score_text: &str,
        prompts: Option<&str>,
        founder: &str,
        directory: &str,
    ) -> Result<(TeamId, ParticipantId), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let team = insert_team(&tx, name, score, score_text, directory)?;
        tx.execute(
            "UPDATE team SET prompts = ?2 WHERE id = ?1",
            (codec::sql(team.get())?, prompts),
        )?;
        let human = insert_participant(&tx, team, founder, ParticipantKind::Human)?;
        tx.commit()?;
        Ok((team, human))
    }

    /// Gives a worker the credential whose SHA-256 hash is `hash`, replacing any earlier one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], including when another participant has that credential.
    pub fn set_credential_hash(
        &mut self,
        participant: ParticipantId,
        hash: &[u8; 32],
    ) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE participant SET credential_hash = ?2 WHERE id = ?1 AND kind = ?3",
            (
                codec::sql(participant.get())?,
                &hash[..],
                codec::kind_to_sql(ParticipantKind::Worker),
            ),
        )?;
        one_worker(changed, participant)
    }

    /// Adds a participant to a team.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], including when the team does not exist.
    pub fn add_participant(
        &mut self,
        team: TeamId,
        role: &str,
        kind: ParticipantKind,
    ) -> Result<ParticipantId, StoreError> {
        insert_participant(&self.conn, team, role, kind)
    }

    /// Adds a stopped worker for `role`, running `agent` at `isolation`, started by
    /// `started_by`; or running what the Human `chosen` for it, kept for each of its starts.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], including when the team does not exist.
    pub fn add_worker(
        &mut self,
        team: TeamId,
        role: &str,
        agent: &str,
        chosen: Option<&Chosen>,
        started_by: ParticipantId,
        isolation: &str,
    ) -> Result<ParticipantId, StoreError> {
        let agent = chosen.map_or(agent, |chosen| chosen.agent.as_str());
        self.conn.execute(
            "INSERT INTO participant
                 (team, role, kind, agent, started_by, isolation, chosen_agent, chosen_model)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            (
                codec::sql(team.get())?,
                role,
                codec::kind_to_sql(ParticipantKind::Worker),
                agent,
                codec::sql(started_by.get())?,
                isolation,
                chosen.map(|chosen| chosen.agent.as_str()),
                chosen.and_then(|chosen| chosen.model.as_deref()),
            ),
        )?;
        Ok(ParticipantId::new(codec::id(
            self.conn.last_insert_rowid(),
        )?))
    }

    /// Records the process a worker runs as, once it has started.
    ///
    /// # Errors
    ///
    /// [`StoreError::TeamClosed`] when the worker's team is closed; [`StoreError::Corrupt`]
    /// when the participant is not a worker; [`StoreError::Database`].
    pub fn set_process(
        &mut self,
        worker: ParticipantId,
        process: Process,
    ) -> Result<(), StoreError> {
        // A start decided before its team was closed must not leave a worker running in it.
        if self.team_of_closed(worker)? {
            return Err(StoreError::TeamClosed);
        }
        let changed = self.conn.execute(
            "UPDATE participant SET pid = ?2, pid_start = ?3, pid_boot = ?4, stopped_why = NULL
             WHERE id = ?1 AND kind = ?5",
            (
                codec::sql(worker.get())?,
                process.pid,
                codec::sql(process.start)?,
                format!("{:032x}", process.boot),
                codec::kind_to_sql(ParticipantKind::Worker),
            ),
        )?;
        one_worker(changed, worker)
    }

    /// Records the agent a worker's latest start ran, which `status` and `view` show: what the
    /// Human named, or what `config.toml` set at that start (FEAT-002/WP-028).
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when the participant is not a worker; [`StoreError::Database`].
    pub fn set_agent(&mut self, worker: ParticipantId, agent: &str) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE participant SET agent = ?2 WHERE id = ?1 AND kind = ?3",
            (
                codec::sql(worker.get())?,
                agent,
                codec::kind_to_sql(ParticipantKind::Worker),
            ),
        )?;
        one_worker(changed, worker)
    }

    /// Records that a worker stopped, and why: no process, and no credential, which dies with
    /// it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when the participant is not a worker; [`StoreError::Database`].
    pub fn set_stopped(&mut self, worker: ParticipantId, why: &str) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE participant SET pid = NULL, pid_start = NULL, pid_boot = NULL,
             credential_hash = NULL, stopped_why = ?3 WHERE id = ?1 AND kind = ?2",
            (
                codec::sql(worker.get())?,
                codec::kind_to_sql(ParticipantKind::Worker),
                why,
            ),
        )?;
        one_worker(changed, worker)
    }

    /// Takes a worker's credential away and keeps its process recorded, with why: for a worker
    /// whose processes may still run after a stop that failed, so a later sweep can find them,
    /// or that did not start.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when the participant is not a worker; [`StoreError::Database`].
    pub fn clear_credential(&mut self, worker: ParticipantId, why: &str) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE participant SET credential_hash = NULL, stopped_why = ?3
             WHERE id = ?1 AND kind = ?2",
            (
                codec::sql(worker.get())?,
                codec::kind_to_sql(ParticipantKind::Worker),
                why,
            ),
        )?;
        one_worker(changed, worker)
    }

    /// Takes every worker's credential away: at daemon start, before any worker runs, so no
    /// credential of an earlier run is honoured, whatever point that run was killed at.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn clear_worker_credentials(&mut self) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE participant SET credential_hash = NULL WHERE kind = ?1",
            [codec::kind_to_sql(ParticipantKind::Worker)],
        )?;
        Ok(())
    }

    /// Closes an open team: from now on it is in no principal's list of teams. Its workers are
    /// left for the caller to stop; their ids are returned, with how many of the team's mails
    /// are not acknowledged. The closing is written to the team's record in the same
    /// transaction, and so is its work (FEAT-004 design, "Closing a team with work"): its
    /// running verification run is recorded untrustworthy, for the caller to kill; its queued
    /// runs are cancelled; every assignment not accepted or abandoned is abandoned with the
    /// reason "team closed", an event each and no notice, and every preparing or live lease
    /// released.
    ///
    /// # Errors
    ///
    /// [`StoreError::TeamClosed`] when the team is closed already; [`StoreError::Database`].
    pub fn close_team(&mut self, team: TeamId) -> Result<Closed, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let work = work::close_work(&tx, team)?;
        let changed = tx.execute(
            "UPDATE team SET closed_at = unixepoch() WHERE id = ?1 AND closed_at IS NULL",
            [codec::sql(team.get())?],
        )?;
        if changed != 1 {
            return Err(StoreError::TeamClosed);
        }
        let workers = read::workers_of(&tx, team)?;
        let unacknowledged = read::unacknowledged_in(&tx, team)?;
        tx.execute(
            "INSERT INTO record (team, participant, kind, detail) VALUES (?1, NULL, ?2, ?3)",
            (
                codec::sql(team.get())?,
                codec::record_kind_to_sql(RecordKind::Close),
                closing_words(workers.len(), unacknowledged, &work),
            ),
        )?;
        crash_point("close");
        tx.commit()?;
        Ok(Closed {
            workers,
            unacknowledged,
            work,
        })
    }

    /// Whether the team of `participant` is closed; false when there is no such participant.
    fn team_of_closed(&self, participant: ParticipantId) -> Result<bool, StoreError> {
        let closed: Option<bool> = self
            .conn
            .prepare_cached(
                "SELECT t.closed_at IS NOT NULL FROM participant p JOIN team t ON t.id = p.team
                 WHERE p.id = ?1",
            )?
            .query_row([codec::sql(participant.get())?], |row| row.get(0))
            .optional()?;
        Ok(closed.unwrap_or(false))
    }

    /// Records a mail, unless the sender sent it before with the same client identifier.
    ///
    /// # Errors
    ///
    /// [`StoreError::ClientIdReused`] when the identifier was used for another recipient or
    /// body; [`StoreError::NotInTeam`] when the sender or recipient is not of the team.
    pub fn send(&mut self, mail: &NewMail) -> Result<Sent, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sent = write::send(&tx, mail)?;
        tx.commit()?;
        Ok(sent)
    }

    /// Applies a batch under the write rule: all of it, or nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::Refused`] when the rule refuses it.
    pub fn apply(&mut self, batch: &Batch) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        write::apply(&tx, batch)?;
        tx.commit()?;
        Ok(())
    }

    /// Appends an entry to a team's record.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn append_record(
        &mut self,
        team: TeamId,
        participant: Option<ParticipantId>,
        kind: RecordKind,
        detail: &str,
    ) -> Result<(), StoreError> {
        let participant = participant.map(|p| codec::sql(p.get())).transpose()?;
        self.conn.execute(
            "INSERT INTO record (team, participant, kind, detail) VALUES (?1, ?2, ?3, ?4)",
            (
                codec::sql(team.get())?,
                participant,
                codec::record_kind_to_sql(kind),
                detail,
            ),
        )?;
        Ok(())
    }

    /// Records the SHA-256 hash of the Human's credential, replacing any earlier one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn set_human_credential_hash(&mut self, hash: &[u8; 32]) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO human (id, credential_hash) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET credential_hash = excluded.credential_hash",
            [&hash[..]],
        )?;
        Ok(())
    }
}

#[cfg(feature = "test-hooks")]
impl Store {
    /// Writes `count` mails from `sender` to `recipient`, each acknowledged by its own completed
    /// turn of the recipient, in one transaction and outside the write rule: a long history for
    /// tests of the operating envelope (REQ-036, AC-021). Only in a build with the `test-hooks`
    /// feature.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn record_history(
        &mut self,
        team: TeamId,
        sender: ParticipantId,
        recipient: ParticipantId,
        count: u32,
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (team, sender, recipient) = (
            codec::sql(team.get())?,
            codec::sql(sender.get())?,
            codec::sql(recipient.get())?,
        );
        for n in 0..count {
            tx.execute(
                "INSERT INTO turn (participant, state, agent_turn) VALUES (?1, 'completed', ?2)",
                (recipient, n.to_string()),
            )?;
            let turn = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO mail (team, sender, recipient, client_id, body, state, turn,
                                   redelivered)
                 VALUES (?1, ?2, ?3, ?4, 'history', 'acknowledged', ?5, 0)",
                (team, sender, recipient, format!("history-{n}"), turn),
            )?;
            let mail = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO delivery (mail, turn, outcome) VALUES (?1, ?2, 'acknowledged')",
                (mail, turn),
            )?;
            tx.execute(
                "INSERT INTO record (team, participant, kind, detail)
                 VALUES (?1, ?2, 'refusal', 'route_not_allowed: send: history')",
                (team, sender),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Writes `count` mails from `sender` to `recipient`, all recorded and never offered, as
    /// the Human's mail stays in Phase 1, in one transaction: for the same tests as
    /// [`Store::record_history`]. Only in a build with the `test-hooks` feature.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn record_unread(
        &mut self,
        team: TeamId,
        sender: ParticipantId,
        recipient: ParticipantId,
        count: u32,
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for n in 0..count {
            tx.execute(
                "INSERT INTO mail (team, sender, recipient, client_id, body, state, turn,
                                   redelivered)
                 VALUES (?1, ?2, ?3, ?4, 'unread', 'recorded', NULL, 0)",
                (
                    codec::sql(team.get())?,
                    codec::sql(sender.get())?,
                    codec::sql(recipient.get())?,
                    format!("unread-{n}"),
                ),
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// An update that should have changed one worker's row.
pub(crate) fn one_worker(changed: usize, participant: ParticipantId) -> Result<(), StoreError> {
    if changed == 1 {
        Ok(())
    } else {
        Err(StoreError::Corrupt(format!(
            "participant {} is not a worker",
            participant.get()
        )))
    }
}

pub(crate) fn insert_team(
    conn: &Connection,
    name: &str,
    score: &str,
    score_text: &str,
    directory: &str,
) -> Result<TeamId, StoreError> {
    conn.execute(
        "INSERT INTO team (name, score, score_text, directory) VALUES (?1, ?2, ?3, ?4)",
        (name, score, score_text, directory),
    )?;
    Ok(TeamId::new(codec::id(conn.last_insert_rowid())?))
}

pub(crate) fn insert_participant(
    conn: &Connection,
    team: TeamId,
    role: &str,
    kind: ParticipantKind,
) -> Result<ParticipantId, StoreError> {
    conn.execute(
        "INSERT INTO participant (team, role, kind) VALUES (?1, ?2, ?3)",
        (codec::sql(team.get())?, role, codec::kind_to_sql(kind)),
    )?;
    Ok(ParticipantId::new(codec::id(conn.last_insert_rowid())?))
}

/// Kills the process at a named point of a transaction, for the crash tests (AC-003); only in a
/// build with the `test-hooks` feature, when `DESCANT_TEST_CRASH_POINT` names the point.
#[cfg(feature = "test-hooks")]
pub(crate) fn crash_point(name: &str) {
    if std::env::var("DESCANT_TEST_CRASH_POINT").is_ok_and(|point| point == name) {
        std::process::abort();
    }
}

#[cfg(not(feature = "test-hooks"))]
pub(crate) fn crash_point(_name: &str) {}
