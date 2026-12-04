//! Where one user's Descant state lives. The daemon and every client compute it the same way.
//!
//! `DESCANT_STATE_DIR` when set, else `$XDG_STATE_HOME/descant`, else
//! `$HOME/.local/state/descant`, on Linux and macOS alike.

use std::fmt;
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

    /// The control channel's socket.
    #[must_use]
    pub fn socket(&self) -> PathBuf {
        self.root.join("daemon.sock")
    }

    /// The file whose lock keeps one daemon per user.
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
