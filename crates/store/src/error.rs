//! What can go wrong in the store.

use std::fmt;

use descant_domain::assignment::WorkRefusal;
use descant_domain::batch::Refused;
use descant_domain::ids::{AssignmentId, MailId, ParticipantId, SessionId};

/// Why a store call failed.
#[derive(Debug)]
pub enum StoreError {
    /// The write rule refused the batch; nothing changed.
    Refused(Refused),
    /// The sender used this client identifier before for another mail, which has this id.
    ClientIdReused(MailId),
    /// The sender or recipient of a mail is not a participant of its team.
    NotInTeam,
    /// The mail a new one replies to is not one its sender sent or received in the team, or
    /// does not exist; the two are not told apart (CHG-001).
    UnknownMail(MailId),
    /// The team is closed: it takes no new process, and cannot be closed again.
    TeamClosed,
    /// The session is not registered, or has ended.
    NoOpenSession(SessionId),
    /// The participant is not a Human's, so no session can attend it.
    NotHuman(ParticipantId),
    /// The file was written by a newer Descant; it was not changed.
    NewerDatabase {
        /// The version in the file.
        found: i64,
        /// The newest version this binary knows.
        supported: i64,
    },
    /// The file holds a value this binary cannot read.
    Corrupt(String),
    /// The backup before an upgrade could not be made; the file was not changed.
    Backup(String),
    /// `domain` refused a work act on what the transaction read (FEAT-004); nothing changed.
    Work(WorkRefusal),
    /// The team has no such assignment.
    UnknownAssignment(AssignmentId),
    /// The store changed since the call read it, so the transition it decided no longer
    /// applies; nothing changed, and the caller reads again.
    Stale(String),
    /// SQLite failed.
    Database(DatabaseError),
}

/// An error from SQLite. Opaque, so that no other crate needs `rusqlite` to handle one.
#[derive(Debug)]
pub struct DatabaseError(rusqlite::Error);

impl fmt::Display for DatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(why) => write!(f, "the store refused the change: {why:?}"),
            Self::ClientIdReused(first) => {
                write!(f, "client identifier already used for mail {}", first.get())
            }
            Self::NotInTeam => f.write_str("sender or recipient is not in the team"),
            Self::UnknownMail(id) => write!(
                f,
                "mail {} is not one the sender sent or received in the team",
                id.get()
            ),
            Self::TeamClosed => f.write_str("the team is closed"),
            Self::NoOpenSession(s) => {
                write!(f, "session {} is not registered or has ended", s.get())
            }
            Self::NotHuman(p) => write!(f, "participant {} is not a Human's", p.get()),
            Self::NewerDatabase { found, supported } => write!(
                f,
                "the database is at version {found}, newer than this Descant ({supported})"
            ),
            Self::Corrupt(what) => write!(f, "unreadable value in the database: {what}"),
            Self::Backup(what) => write!(f, "backing up the database before upgrading it: {what}"),
            Self::Work(refusal) => write!(f, "{}: {refusal}", refusal.code()),
            Self::UnknownAssignment(a) => write!(f, "the team has no assignment {}", a.get()),
            Self::Stale(what) => write!(f, "the store changed since the call read it: {what}"),
            Self::Database(e) => write!(f, "database error: {e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(DatabaseError(e))
    }
}

impl From<Refused> for StoreError {
    fn from(why: Refused) -> Self {
        Self::Refused(why)
    }
}
