//! Embedded, forward-only migrations (D-003). WP-003 adds the backup and the notice before an
//! upgrade.

use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};

use crate::StoreError;

/// Every migration, in order; migration `n` (from 1) brings the file to version `n`.
const MIGRATIONS: &[&str] = &[include_str!("migrations/0001.sql")];

/// The schema version this binary writes.
#[allow(clippy::cast_possible_wrap)] // a handful of migrations
pub const VERSION: i64 = MIGRATIONS.len() as i64;

/// Brings the file to [`VERSION`] in one transaction, or refuses a newer one untouched.
pub(crate) fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found = version(&tx)?;
    if found > VERSION {
        return Err(StoreError::NewerDatabase {
            found,
            supported: VERSION,
        });
    }
    for (n, sql) in (1..).zip(MIGRATIONS) {
        if n > found {
            tx.execute_batch(sql)?;
        }
    }
    if found < VERSION {
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('schema_version', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [VERSION],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Refuses a file written by a newer Descant before the store opens it for writing. The check
/// uses its own read-only connection: a read-write one could recover or checkpoint the file's
/// WAL, and the last one to close deletes it. A read-only connection does neither; it reads the
/// WAL, and may create the shared-memory index beside it, which holds no data.
pub(crate) fn refuse_newer(path: &Path) -> Result<(), StoreError> {
    if !path.exists() {
        return Ok(());
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let found = version(&conn)?;
    if found > VERSION {
        return Err(StoreError::NewerDatabase {
            found,
            supported: VERSION,
        });
    }
    Ok(())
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
