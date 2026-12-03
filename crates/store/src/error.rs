//! What can go wrong in the store.

use std::fmt;

use descant_domain::batch::Refused;
use descant_domain::ids::MailId;

/// Why a store call failed.
#[derive(Debug)]
pub enum StoreError {
    /// The write rule refused the batch; nothing changed.
    Refused(Refused),
    /// The sender used this client identifier before for another mail, which has this id.
    ClientIdReused(MailId),
    /// The sender or recipient of a mail is not a participant of its team.
    NotInTeam,
    /// A batch recorded a new mail; only `Store::send` records mail.
    RecordThroughSend,
    /// The file was written by a newer Descant; it was not changed.
    NewerDatabase {
        /// The version in the file.
        found: i64,
        /// The newest version this binary knows.
        supported: i64,
    },
    /// The file holds a value this binary cannot read.
    Corrupt(String),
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
            Self::RecordThroughSend => f.write_str("new mail is recorded only by send"),
            Self::NewerDatabase { found, supported } => write!(
                f,
                "the database is at version {found}, newer than this Descant ({supported})"
            ),
            Self::Corrupt(what) => write!(f, "unreadable value in the database: {what}"),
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
