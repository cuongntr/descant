//! The state directory: private permissions, one daemon per state directory (so per user), the store and the Human's
//! credential, all settled before the socket is bound.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use descant_protocol::{MustExist, StateDir};
use descant_store::Store;

use crate::DaemonError;
use crate::credential;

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
    // Checked before anything is created under it, and again once the directory exists.
    let check = |must_exist| {
        state
            .check_private(must_exist)
            .map_err(|e| DaemonError::Unsafe(e.to_string()))
    };
    check(MustExist::Nothing)?;
    private_dir(state.root())?;
    check(MustExist::Directory)?;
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
    let mut store = Store::open(&database)?;
    let human = credential::human(&state.human_credential(), &mut store)?;
    Ok(Prepared { lock, store, human })
}

/// Creates the directory 0700, or checks that an existing one is not wider.
fn private_dir(root: &Path) -> Result<(), DaemonError> {
    if let Some(parent) = root.parent() {
        fs::create_dir_all(parent)
            .map_err(DaemonError::io(format!("creating {}", parent.display())))?;
    }
    match DirBuilder::new().mode(0o700).create(root) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => refuse_wider(root),
        Err(e) => Err(DaemonError::io(format!("creating {}", root.display()))(e)),
    }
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
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&partial, path))
        .map_err(DaemonError::io(doing()))
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
