//! Where one user's Descant state lives. The daemon and every client compute it the same way.
//!
//! `DESCANT_STATE_DIR` when set, else `$XDG_STATE_HOME/descant`, else
//! `$HOME/.local/state/descant`, on Linux and macOS alike.

use std::fmt;
use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

/// The state directory and the files in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDir {
    root: PathBuf,
}

/// The state directory could not be located.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDirError;

impl fmt::Display for StateDirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("cannot locate the state directory: set DESCANT_STATE_DIR or HOME")
    }
}

impl std::error::Error for StateDirError {}

/// The state directory, its socket, or a directory above it could be changed by another user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsafeState(pub String);

impl fmt::Display for UnsafeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UnsafeState {}

impl StateDir {
    /// The state directory from the environment.
    ///
    /// # Errors
    ///
    /// [`StateDirError`] when none of the variables is set.
    pub fn from_env() -> Result<Self, StateDirError> {
        let var = |name| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let root = var("DESCANT_STATE_DIR")
            .or_else(|| var("XDG_STATE_HOME").map(|p| p.join("descant")))
            .or_else(|| var("HOME").map(|p| p.join(".local/state/descant")))
            .ok_or(StateDirError)?;
        Ok(Self::at(root))
    }

    /// A state directory at `root`.
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The directory itself.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Checks that no other user can have placed or replaced anything here, as OpenSSH's
    /// `StrictModes` does: every directory above the state directory belongs to this user or
    /// to root and only they can write it, unless it is sticky (like `/tmp`, where no one can
    /// rename another's entries); the state directory is a directory of this user's, 0700 or
    /// narrower; the socket, if there is one, is a socket of this user's, 0600 or narrower.
    /// With that, nothing checked can be swapped between the check and its use. Parts that do
    /// not exist yet pass.
    ///
    /// # Errors
    ///
    /// [`UnsafeState`] naming the path and what is wrong with it.
    pub fn check_private(&self) -> Result<(), UnsafeState> {
        let me = rustix::process::geteuid().as_raw();
        // Every directory a lookup of the root passes through: each directory of its absolute
        // path as written, resolved, with every directory above where it resolves to. A link is
        // checked through the directory it sits in, which is itself on the written path.
        // Whoever can change any of them could redirect the lookup.
        let absolute = if self.root.is_absolute() {
            self.root.clone()
        } else {
            let here = std::env::current_dir().map_err(|e| unsafe_io(Path::new("."), &e))?;
            here.join(&self.root)
        };
        let mut checked = std::collections::BTreeSet::new();
        for written in absolute.ancestors().skip(1).filter(|dir| dir.is_dir()) {
            let real = fs::canonicalize(written).map_err(|e| unsafe_io(written, &e))?;
            for dir in real.ancestors() {
                if checked.insert(dir.to_owned()) {
                    check_above(dir, me)?;
                }
            }
        }
        for (path, what) in [(self.root.clone(), "directory"), (self.socket(), "socket")] {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let kind = if what == "directory" {
                meta.file_type().is_dir()
            } else {
                meta.file_type().is_socket()
            };
            if !kind || meta.uid() != me || meta.mode() & 0o077 != 0 {
                return Err(UnsafeState(format!(
                    "{} is not a private {what} of yours (owner {}, mode {:o}); if it is yours, \
                     run `chmod go-rwx {}`",
                    path.display(),
                    meta.uid(),
                    meta.mode() & 0o777,
                    path.display()
                )));
            }
        }
        Ok(())
    }

    /// The control channel's socket.
    #[must_use]
    pub fn socket(&self) -> PathBuf {
        self.root.join("daemon.sock")
    }

    /// The file whose lock keeps one daemon per state directory, and so per user.
    #[must_use]
    pub fn lock(&self) -> PathBuf {
        self.root.join("daemon.lock")
    }

    /// Where the daemon writes what it reports.
    #[must_use]
    pub fn log(&self) -> PathBuf {
        self.root.join("daemon.log")
    }

    /// The state database.
    #[must_use]
    pub fn database(&self) -> PathBuf {
        self.root.join("descant.db")
    }

    /// The Human's credential.
    #[must_use]
    pub fn human_credential(&self) -> PathBuf {
        self.root.join("human.credential")
    }
}

/// A directory above the state directory: this user's or root's, and writable by no one else
/// unless it is sticky.
fn check_above(dir: &Path, me: u32) -> Result<(), UnsafeState> {
    let meta = fs::metadata(dir).map_err(|e| unsafe_io(dir, &e))?;
    let others_write = meta.mode() & 0o022 != 0 && meta.mode() & 0o1000 == 0;
    if (meta.uid() == me || meta.uid() == 0) && !others_write {
        return Ok(());
    }
    Err(UnsafeState(format!(
        "{} above the state directory can be changed by another user (owner {}, mode {:o}); \
         keep Descant's state under a directory only you can change, or set DESCANT_STATE_DIR",
        dir.display(),
        meta.uid(),
        meta.mode() & 0o7777
    )))
}

fn unsafe_io(path: &Path, e: &std::io::Error) -> UnsafeState {
    UnsafeState(format!("cannot check {}: {e}", path.display()))
}
