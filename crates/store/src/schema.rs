//! Embedded, forward-only migrations (D-003), and what comes before one runs (FEAT-002 design,
//! "Data model and migration"): a file newer than the binary is refused before it is opened for
//! writing; an older one is copied to a backup, and the daemon shows the downgrade notice,
//! before the migrations run in one transaction.

use std::borrow::Cow;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};

use crate::StoreError;

/// Every migration this binary ships, in order; migration `n` (from 1) brings the file to
/// version `n`.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001.sql"),
    include_str!("migrations/0002.sql"),
    include_str!("migrations/0003.sql"),
    include_str!("migrations/0004.sql"),
    include_str!("migrations/0005.sql"),
    include_str!("migrations/0006.sql"),
    include_str!("migrations/0007.sql"),
];

/// The schema version this binary writes.
#[allow(clippy::cast_possible_wrap)] // a handful of migrations
pub const VERSION: i64 = MIGRATIONS.len() as i64;

/// The migrations a store is brought up to: the shipped ones, or, in tests of an upgrade, those
/// and one more.
#[derive(Debug, Clone)]
pub struct Schema {
    migrations: Vec<Cow<'static, str>>,
}

impl Schema {
    /// The migrations this binary ships.
    #[must_use]
    pub fn shipped() -> Self {
        Self {
            migrations: MIGRATIONS.iter().map(|sql| Cow::Borrowed(*sql)).collect(),
        }
    }

    /// The shipped migrations and `sql` after them, as a later release would add it: for tests
    /// of an upgrade (AC-017), since no earlier release exists to upgrade from.
    #[must_use]
    pub fn with_test_migration(sql: String) -> Self {
        let mut schema = Self::shipped();
        schema.migrations.push(Cow::Owned(sql));
        schema
    }

    /// The version these migrations bring a file to.
    #[must_use]
    pub fn version(&self) -> i64 {
        i64::try_from(self.migrations.len()).unwrap_or(i64::MAX)
    }
}

/// An upgrade opening a file would run: from the file's version to the schema's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Upgrade {
    /// The version in the file.
    pub from: i64,
    /// The version it is brought to.
    pub to: i64,
}

/// Brings the file to `schema`'s version in one transaction, or refuses a newer one untouched.
pub(crate) fn migrate(conn: &mut Connection, schema: &Schema) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found = version(&tx)?;
    let target = schema.version();
    if found > target {
        return Err(StoreError::NewerDatabase {
            found,
            supported: target,
        });
    }
    for (n, sql) in (1..).zip(&schema.migrations) {
        if n > found {
            tx.execute_batch(sql)?;
        }
    }
    if found < target {
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('schema_version', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [target],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// The upgrade opening the file at `path` with `schema` would run: none for a file that does
/// not exist yet, is empty, or is at the schema's version. A file written by a newer Descant is
/// refused. It reads on its own read-only connection: a read-write one could recover or
/// checkpoint the file's WAL, and the last one to close deletes it. A read-only connection does
/// neither; it reads the WAL, and may create the shared-memory index beside it, which holds no
/// data.
pub(crate) fn upgrade(path: &Path, schema: &Schema) -> Result<Option<Upgrade>, StoreError> {
    if !path.exists() {
        return Ok(None);
    }
    let conn = read_only(path)?;
    let found = version(&conn)?;
    let to = schema.version();
    if found > to {
        return Err(StoreError::NewerDatabase {
            found,
            supported: to,
        });
    }
    Ok((found > 0 && found < to).then_some(Upgrade { from: found, to }))
}

/// Copies the database at `path`, with what its WAL holds, into `to`, a file this creates with
/// mode 0600 and that must not exist yet. `VACUUM INTO` writes one consistent copy without a
/// WAL of its own, read on a read-only connection like [`upgrade`].
pub(crate) fn back_up(path: &Path, to: &Path) -> Result<(), StoreError> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .map_err(|e| StoreError::Backup(format!("creating {}: {e}", to.display())))?;
    let target = to
        .to_str()
        .ok_or_else(|| StoreError::Backup(format!("{} is not UTF-8", to.display())))?;
    read_only(path)?.execute("VACUUM INTO ?1", [target])?;
    Ok(())
}

/// A read-only connection that changes nothing beside the file. With a WAL, SQLite reads it and
/// may create the shared-memory index. Without one, every commit is in the main file, which is
/// then read as immutable: an ordinary read-only connection would create an empty WAL and index.
/// Nothing writes the file meanwhile: the daemon holds its lock.
fn read_only(path: &Path) -> Result<Connection, StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let wal = path.with_file_name(format!(
        "{}-wal",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    if wal.exists() {
        return Ok(Connection::open_with_flags(path, flags)?);
    }
    let text = path
        .to_str()
        .ok_or_else(|| StoreError::Corrupt(format!("{} is not UTF-8", path.display())))?;
    // A URI: `%`, `?` and `#` would be read as its own syntax.
    let escaped = text
        .replace('%', "%25")
        .replace('?', "%3f")
        .replace('#', "%23");
    let uri = format!("file:{escaped}?immutable=1");
    Ok(Connection::open_with_flags(
        uri,
        flags | OpenFlags::SQLITE_OPEN_URI,
    )?)
}

/// The file's version; 0 for an empty file.
fn version(conn: &Connection) -> Result<i64, StoreError> {
    let has_meta: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'meta')",
        [],
        |row| row.get(0),
    )?;
    if !has_meta {
        return Ok(0);
    }
    let found = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    found.ok_or_else(|| StoreError::Corrupt("meta has no schema_version".to_owned()))
}
