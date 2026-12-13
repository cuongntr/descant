//! The state directory: private permissions, one daemon per state directory (so per user), the store and the Human's
//! credential, all settled before the socket is bound.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use descant_protocol::StateDir;
use descant_store::{Schema, Store, Upgrade};

use crate::DaemonError;
use crate::copies::Copies;
use crate::{credential, verification, work, workers};

/// What [`prepare`] leaves the server: the lock it must hold while it runs, the store, and the
/// hash of the Human's credential.
#[derive(Debug)]
pub(crate) struct Prepared {
    pub(crate) lock: File,
    pub(crate) store: Store,
    pub(crate) human: [u8; 32],
}

/// Permission bits other users would need to read, write or enter.
const OTHERS: u32 = 0o077;

pub(crate) fn prepare(state: &StateDir) -> Result<Prepared, DaemonError> {
    // Every directory made on the way is made inside one already checked.
    state
        .create_private()
        .map_err(|e| DaemonError::Unsafe(e.to_string()))?;
    let lock = lock(&state.lock())?;
    let database = state.database();
    for path in [
        database.clone(),
        sibling(&database, "-wal"),
        sibling(&database, "-shm"),
        state.human_credential(),
        state.log(),
        // A socket left by a killed daemon is removed before binding, but not if it is wider:
        // something other than a daemon of this user may have made it.
        state.socket(),
    ] {
        refuse_wider(&path)?;
    }
    // SQLite gives the -wal and -shm files the database file's permissions, so creating it
    // private first keeps all three private.
    create_private(&database)?;
    let schema = schema();
    // A newer file is refused here untouched; an older one is copied before the notice, and
    // the notice comes before the migrations (REQ-042). `descant daemon start` has shown the
    // notice already, before starting this daemon.
    if let Some(upgrade) = Store::upgrade(&database, &schema)? {
        let backup = backup_path(state, upgrade.from);
        Store::back_up(&database, &backup)?;
        eprintln!(
            "descant daemon: notice: {}",
            upgrade_notice(upgrade, &database)
        );
        eprintln!(
            "descant daemon: notice: {}",
            going_back(upgrade, &backup, &database)
        );
        crate::test_hold_migration();
    }
    let mut store = Store::open_with(&database, &schema)?;
    let human = credential::human(&state.human_credential(), &mut store)?;
    create_private_dir(&state.workers())?;
    let extension = state.pi_extension();
    if let Some(dir) = extension.parent() {
        create_private_dir(dir)?;
    }
    // This binary's own, whatever an earlier one wrote.
    write_private(&extension, descant_agents::pi::EXTENSION)?;
    create_private_dir(&state.verification())?;
    workers::reconcile(&mut store, state)?;
    // Before any queued run starts: the serving that starts them comes after.
    verification::reconcile(&mut store, state)?;
    let copies = Copies::new(state.clone());
    work::release_preparing(&mut store, &copies)?;
    // A daemon killed between a team's closing and the removal of its copies: finished here.
    let running = store.running_workers()?;
    for team in store.teams()?.into_iter().filter(|t| t.closed) {
        let dir = state.copies().join(team.id.get().to_string());
        if std::fs::symlink_metadata(dir).is_ok() {
            // A worker still running after the reconciling above keeps its copy until a start
            // finds it ended.
            let kept: std::collections::HashSet<_> = running
                .iter()
                .filter(|w| w.team == team.id)
                .map(|w| w.id)
                .collect();
            match copies.remove_team(team.id, &kept) {
                Ok(()) => eprintln!(
                    "descant daemon: removed the copies of closed team {}",
                    team.id.get()
                ),
                Err(e) => eprintln!(
                    "descant daemon: removing the copies of closed team {}: {e}",
                    team.id.get()
                ),
            }
        }
    }
    Ok(Prepared { lock, store, human })
}

/// Where the copy of the database at `version` goes before an upgrade: beside it, named by the
/// version and the time, so no earlier copy is replaced.
fn backup_path(state: &StateDir, version: i64) -> PathBuf {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let name = format!("descant.db.v{version}-{millis}.bak");
    state.root().join(name)
}

/// The migrations this daemon brings its database to: the shipped ones, or in a test of an
/// upgrade, those and the test's.
fn schema() -> Schema {
    crate::test_schema().unwrap_or_else(Schema::shipped)
}

/// The downgrade notice the daemon of `state` would give as it starts, without changing
/// anything: none when its database needs no upgrade.
pub(crate) fn pending_notice(state: &StateDir) -> Result<Option<String>, DaemonError> {
    let database = state.database();
    Ok(Store::upgrade(&database, &schema())?.map(|upgrade| upgrade_notice(upgrade, &database)))
}

/// The downgrade notice: what is about to happen, and that an older Descant cannot undo it.
fn upgrade_notice(upgrade: Upgrade, database: &Path) -> String {
    format!(
        "upgrading the state database {database} from version {from} to {to}. Descant cannot \
         be downgraded: an older Descant refuses a database this one has upgraded. A copy at \
         version {from} is kept beside it.",
        from = upgrade.from,
        to = upgrade.to,
        database = database.display(),
    )
}

/// Where the copy is, and how to go back to an older Descant with it.
fn going_back(upgrade: Upgrade, backup: &Path, database: &Path) -> String {
    format!(
        "the copy at version {from} is {backup}; to go back to an older Descant, stop the \
         daemon, remove {database} and its -wal and -shm files, and put the copy in its place.",
        from = upgrade.from,
        backup = backup.display(),
        database = database.display(),
    )
}

/// Takes the exclusive lock that keeps one daemon per state directory, and writes this process's id into
/// the lock file for whoever looks.
fn lock(path: &Path) -> Result<File, DaemonError> {
    refuse_wider(path)?;
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .map_err(DaemonError::io(format!("opening {}", path.display())))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Err(DaemonError::AlreadyRunning),
        Err(fs::TryLockError::Error(e)) => {
            return Err(DaemonError::io(format!("locking {}", path.display()))(e));
        }
    }
    file.set_len(0)
        .and_then(|()| writeln!(file, "{}", std::process::id()))
        .map_err(DaemonError::io(format!("writing {}", path.display())))?;
    Ok(file)
}

/// Refuses a file or directory that other users may use. A missing one is fine.
pub(crate) fn refuse_wider(path: &Path) -> Result<(), DaemonError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let mode = meta.permissions().mode() & 0o777;
            if mode & OTHERS == 0 {
                Ok(())
            } else {
                Err(DaemonError::WiderPermissions {
                    path: path.to_owned(),
                    mode,
                })
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(DaemonError::io(format!("reading {}", path.display()))(e)),
    }
}

/// Creates a directory with mode 0700 unless it exists, and refuses one open to others.
fn create_private_dir(path: &Path) -> Result<(), DaemonError> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => refuse_wider(path),
        Err(e) => Err(DaemonError::io(format!("creating {}", path.display()))(e)),
    }
}

/// Creates an empty file with mode 0600 unless it exists.
fn create_private(path: &Path) -> Result<(), DaemonError> {
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(DaemonError::io(format!("creating {}", path.display()))(e)),
    }
}

/// Writes `text` to `path` with mode 0600, replacing it whole: through a new file renamed over
/// it, so a reader sees the old text or the new, never part of either.
pub(crate) fn write_private(path: &Path, text: &str) -> Result<(), DaemonError> {
    let partial = sibling(path, ".partial");
    let doing = || format!("writing {}", path.display());
    let _ = fs::remove_file(&partial);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&partial)
        .map_err(DaemonError::io(doing()))?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&partial, path));
    if written.is_err() {
        // A card's or a credential's text is not left behind.
        let _ = fs::remove_file(&partial);
    }
    written.map_err(DaemonError::io(doing()))
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
