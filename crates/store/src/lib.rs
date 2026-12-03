//! The SQLite store: schema, migrations, transactions; rows to and from domain types.
//!
//! One file per user, in WAL mode, written by one writer (D-003). Mail and turn state are
//! written only by [`Store::apply`] and [`Store::send`], from a [`Batch`] that `domain` built,
//! under the write rule of the FEAT-002 design ("The turn proof"): a batch is applied in one
//! transaction, all or nothing, and only if no [`Refused`] case holds. Everything read comes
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
use descant_domain::ids::{ClientId, ParticipantId, ParticipantKind, TeamId};
use descant_domain::mail::Body;
use descant_domain::turn::AbandonCause;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};

pub use descant_domain::batch::Refused;
pub use error::{DatabaseError, StoreError};
pub use read::{Delivery, DeliveryOutcome, RecordEntry};
pub use schema::VERSION;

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
    Recorded(descant_domain::ids::MailId),
    /// The same mail was sent before with the same client identifier; this is its id.
    Repeated(descant_domain::ids::MailId),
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
}

impl Store {
    /// Opens the database at `path`, creating it at [`VERSION`] if it does not exist.
    ///
    /// # Errors
    ///
    /// [`StoreError::NewerDatabase`] when the file was written by a newer Descant, before
    /// anything in it changes; [`StoreError::Database`] when SQLite fails.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        // Before the file is opened for writing: a newer file stays exactly as it was.
        schema::refuse_newer(path)?;
        let mut conn = Connection::open_with_flags(path, flags)?;
        // FULL: a committed offer survives a power loss as well as a killed process, so no
        // batch is ever written to a worker without its turn on disk.
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        schema::migrate(&mut conn)?;
        Ok(Self { conn })
    }

    /// Founds a team from a score, by name.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`], including when the name is taken.
    pub fn create_team(&mut self, name: &str, score: &str) -> Result<TeamId, StoreError> {
        self.conn.execute(
            "INSERT INTO team (name, score) VALUES (?1, ?2)",
            (name, score),
        )?;
        Ok(TeamId::new(codec::id(self.conn.last_insert_rowid())?))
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
        self.conn.execute(
            "INSERT INTO participant (team, role, kind) VALUES (?1, ?2, ?3)",
            (codec::sql(team.get())?, role, codec::kind_to_sql(kind)),
        )?;
        Ok(ParticipantId::new(codec::id(
            self.conn.last_insert_rowid(),
        )?))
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
    /// [`StoreError::Refused`] when the rule refuses it; [`StoreError::RecordThroughSend`]
    /// when it records a new mail, which only [`Store::send`] does.
    pub fn apply(&mut self, batch: &Batch) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        write::apply(&tx, batch)?;
        tx.commit()?;
        Ok(())
    }

    /// Ends every open turn unfinished for `cause` and returns its mail to pending, marked
    /// redelivered, in one transaction. The daemon does this on start, after killing orphaned
    /// workers (`DaemonRestarted`). Returns the turns it ended.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when a turn cannot be ended; then none is.
    pub fn abandon_open_turns(
        &mut self,
        cause: AbandonCause,
    ) -> Result<Vec<descant_domain::ids::TurnId>, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut ended = Vec::new();
        for turn in read::open_turns(&tx)? {
            let id = turn.id();
            let offered = read::offered_in(&tx, id)?;
            let batch = turn
                .abandon(cause)
                .return_batch(&offered)
                .map_err(|e| StoreError::Corrupt(format!("turn {}: {e:?}", id.get())))?;
            write::apply(&tx, &batch)?;
            ended.push(id);
        }
        tx.commit()?;
        Ok(ended)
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
}
