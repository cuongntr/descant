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
mod read;
mod schema;
mod write;

use std::path::Path;

use descant_domain::batch::Batch;
use descant_domain::ids::{ClientId, MailId, ParticipantId, ParticipantKind, TeamId};
use descant_domain::mail::Body;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};

pub use descant_domain::batch::Refused;
pub use error::{DatabaseError, StoreError};
pub use read::{Delivery, DeliveryOutcome, HumanMail, OfferedMail, RecordEntry, Team, Worker};
pub use schema::{Schema, Upgrade, VERSION};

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
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let team = insert_team(&tx, name, score, score_text, directory)?;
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

    /// Adds a stopped worker for `role`, running `agent`, started by `started_by`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], including when the team does not exist.
    pub fn add_worker(
        &mut self,
        team: TeamId,
        role: &str,
        agent: &str,
        started_by: ParticipantId,
    ) -> Result<ParticipantId, StoreError> {
        self.conn.execute(
            "INSERT INTO participant (team, role, kind, agent, started_by, isolation)
             VALUES (?1, ?2, ?3, ?4, ?5, 'none')",
            (
                codec::sql(team.get())?,
                role,
                codec::kind_to_sql(ParticipantKind::Worker),
                agent,
                codec::sql(started_by.get())?,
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
    /// [`StoreError::Corrupt`] when the participant is not a worker; [`StoreError::Database`].
    pub fn set_process(
        &mut self,
        worker: ParticipantId,
        process: Process,
    ) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE participant SET pid = ?2, pid_start = ?3, pid_boot = ?4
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

    /// Records that a worker stopped: no process, and no credential, which dies with it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when the participant is not a worker; [`StoreError::Database`].
    pub fn set_stopped(&mut self, worker: ParticipantId) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE participant SET pid = NULL, pid_start = NULL, pid_boot = NULL,
             credential_hash = NULL WHERE id = ?1 AND kind = ?2",
            (
                codec::sql(worker.get())?,
                codec::kind_to_sql(ParticipantKind::Worker),
            ),
        )?;
        one_worker(changed, worker)
    }

    /// Takes a worker's credential away and keeps its process recorded: for a worker whose
    /// processes may still run after a stop that failed, so a later sweep can find them.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when the participant is not a worker; [`StoreError::Database`].
    pub fn clear_credential(&mut self, worker: ParticipantId) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE participant SET credential_hash = NULL WHERE id = ?1 AND kind = ?2",
            (
                codec::sql(worker.get())?,
                codec::kind_to_sql(ParticipantKind::Worker),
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

/// An update that should have changed one worker's row.
fn one_worker(changed: usize, participant: ParticipantId) -> Result<(), StoreError> {
    if changed == 1 {
        Ok(())
    } else {
        Err(StoreError::Corrupt(format!(
            "participant {} is not a worker",
            participant.get()
        )))
    }
}

fn insert_team(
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

fn insert_participant(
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
