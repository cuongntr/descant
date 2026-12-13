//! Where one user's Descant state lives. The daemon and every client compute it the same way.
//!
//! `DESCANT_STATE_DIR` when set, else `$XDG_STATE_HOME/descant`, else
//! `$HOME/.local/state/descant`, on Linux and macOS alike.

use std::collections::VecDeque;
use std::fmt;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
use std::path::{Component, Path, PathBuf};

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

/// Why [`StateDir::check_private`] refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsafeState {
    /// A part the caller required does not exist.
    Missing(PathBuf),
    /// The state directory, its socket, or a directory above it could be changed by another
    /// user; the words say which and how to fix it.
    Unsafe(String),
}

/// What [`StateDir::check_private`] requires to exist. What exists is always checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MustExist {
    /// Nothing: before the state directory is created.
    Nothing,
    /// The state directory.
    Directory,
    /// The state directory and the socket: before a client connects.
    Socket,
}

impl fmt::Display for UnsafeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(path) => write!(f, "{} does not exist", path.display()),
            Self::Unsafe(what) => f.write_str(what),
        }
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
    /// With that, nothing checked can be swapped between the check and its use. A part that
    /// does not exist passes unless `must_exist` requires it, in one lookup with the rest, so
    /// that nothing can appear in its place between a check of existence and this one.
    ///
    /// # Errors
    ///
    /// [`UnsafeState`] naming the path and what is wrong with it.
    pub fn check_private(&self, must_exist: MustExist) -> Result<(), UnsafeState> {
        let me = rustix::process::geteuid().as_raw();
        let absolute = self.absolute()?;
        if let Some(parent) = absolute.parent() {
            let missing = if must_exist == MustExist::Nothing {
                Missing::Allow
            } else {
                Missing::Refuse
            };
            walk_checked(parent, me, missing)?;
        }
        let parts = [
            (
                self.root.clone(),
                "directory",
                must_exist != MustExist::Nothing,
            ),
            (self.socket(), "socket", must_exist == MustExist::Socket),
        ];
        for (path, what, required) in parts {
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(_) if required => return Err(UnsafeState::Missing(path)),
                Err(_) => continue,
            };
            let kind = if what == "directory" {
                meta.file_type().is_dir()
            } else {
                meta.file_type().is_socket()
            };
            if !kind || meta.uid() != me || meta.mode() & 0o077 != 0 {
                return Err(UnsafeState::Unsafe(format!(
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

    /// Creates the state directory, and any directory above it that is missing, each 0700 and
    /// each in a directory checked first, then checks it as [`MustExist::Directory`].
    ///
    /// # Errors
    ///
    /// [`UnsafeState`] as [`StateDir::check_private`], or when a directory cannot be made.
    pub fn create_private(&self) -> Result<(), UnsafeState> {
        let me = rustix::process::geteuid().as_raw();
        walk_checked(&self.absolute()?, me, Missing::Create)?;
        self.check_private(MustExist::Directory)
    }

    fn absolute(&self) -> Result<PathBuf, UnsafeState> {
        if self.root.is_absolute() {
            return Ok(self.root.clone());
        }
        let here = std::env::current_dir().map_err(|e| unsafe_io(Path::new("."), &e))?;
        Ok(here.join(&self.root))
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

    /// `setup.lock`: held by `descant setup` and its removal for their whole run.
    #[must_use]
    pub fn setup_lock(&self) -> PathBuf {
        self.root.join("setup.lock")
    }

    /// `setup-backup/`: a copy of each agent file setup changed, made before its first change.
    #[must_use]
    pub fn setup_backup(&self) -> PathBuf {
        self.root.join("setup-backup")
    }

    /// The registration key of attended sessions, which setup writes (FEAT-003, D-010).
    #[must_use]
    pub fn attended_key(&self) -> PathBuf {
        self.root.join("attended.key")
    }

    /// The directory of the running workers' credential files.
    #[must_use]
    pub fn workers(&self) -> PathBuf {
        self.root.join("workers")
    }

    /// A worker's credential file, while it runs.
    #[must_use]
    pub fn worker_credential(&self, participant: u64) -> PathBuf {
        self.workers().join(format!("{participant}.credential"))
    }

    /// A worker's role card (D-015), while it runs: a 0600 file its agent reads at launch, so the
    /// card is never in the process's arguments.
    #[must_use]
    pub fn worker_card(&self, participant: u64) -> PathBuf {
        self.workers().join(format!("{participant}.card"))
    }

    /// The working copies of writers (D-011): `copies/<team>/<participant>/`, each holding the
    /// copy's Git directory `git` and its working tree `tree`.
    #[must_use]
    pub fn copies(&self) -> PathBuf {
        self.root.join("copies")
    }

    /// The directory of the working copy of `participant` in `team`.
    #[must_use]
    pub fn copy(&self, team: u64, participant: u64) -> PathBuf {
        self.copies()
            .join(team.to_string())
            .join(participant.to_string())
    }

    /// The directory of a team's verification copy (FEAT-004 design, "Verification"):
    /// `copies/<team>/verify`, holding `git` and `tree` as a writer's copy does.
    #[must_use]
    pub fn verification_copy(&self, team: u64) -> PathBuf {
        self.copies().join(team.to_string()).join("verify")
    }

    /// The logs of verification runs, each run's output alone: `verification/`.
    #[must_use]
    pub fn verification(&self) -> PathBuf {
        self.root.join("verification")
    }

    /// The log of verification run `run`: `verification/<run>.log`, 0600.
    #[must_use]
    pub fn verification_log(&self, run: u64) -> PathBuf {
        self.verification().join(format!("{run}.log"))
    }

    /// Descant's extension for pi, written from the daemon's binary as it starts; pi workers
    /// load it.
    #[must_use]
    pub fn pi_extension(&self) -> PathBuf {
        self.root.join("pi").join("descant-pi.js")
    }
}

/// The Human's configuration file: `config.toml` in `DESCANT_CONFIG_DIR` when set, else in
/// `$XDG_CONFIG_HOME/descant`, else in `$HOME/.config/descant`; `None` when none is set.
#[must_use]
pub fn config_file() -> Option<PathBuf> {
    let var = |name| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let dir = var("DESCANT_CONFIG_DIR")
        .or_else(|| var("XDG_CONFIG_HOME").map(|p| p.join("descant")))
        .or_else(|| var("HOME").map(|p| p.join(".config/descant")))?;
    Some(dir.join("config.toml"))
}

/// What [`walk_checked`] does with a component that does not exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Missing {
    Allow,
    Refuse,
    Create,
}

/// The most symbolic links one lookup follows, as Linux's own limit.
const MAX_LINKS: u32 = 40;

/// Looks `path` up one component at a time, as the kernel would, and checks everything the
/// lookup depends on: every directory it passes through ([`check_above`]), and every symbolic
/// link it follows, wherever it is found, which must be this user's or root's (in a sticky
/// directory a link's owner can still replace it). With all of these unchangeable by others,
/// the lookup cannot be redirected between the check and its use. A part that does not exist
/// ends the walk, is refused, or is created 0700 and walked on, as `missing` says: a part
/// created by anyone after the walk would not have been checked.
fn walk_checked(path: &Path, me: u32, missing: Missing) -> Result<(), UnsafeState> {
    // Each entry is one component, owned, so a link's target can be spliced in.
    let mut pending: VecDeque<PathBuf> = path
        .components()
        .map(|c| PathBuf::from(c.as_os_str()))
        .collect();
    let mut here = PathBuf::from("/");
    check_above(&here, me)?;
    let mut links = 0;
    loop {
        let Some(part) = pending.pop_front() else {
            return Ok(());
        };
        let Some(part) = part.components().next() else {
            continue;
        };
        let name = match part {
            Component::RootDir => {
                here = PathBuf::from("/");
                continue;
            }
            Component::CurDir | Component::Prefix(_) => continue,
            Component::ParentDir => {
                here.pop();
                continue;
            }
            Component::Normal(name) => name,
        };
        let next = here.join(name);
        let meta = match fs::symlink_metadata(&next) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match missing {
                Missing::Allow => return Ok(()),
                Missing::Refuse => return Err(UnsafeState::Missing(next)),
                Missing::Create => {
                    // Made in a directory just checked, which no one else can change, so it is
                    // the directory made here that the walk goes on from.
                    match DirBuilder::new().mode(0o700).create(&next) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(unsafe_io(&next, &e)),
                    }
                    pending.push_front(PathBuf::from(name));
                    continue;
                }
            },
            Err(e) => return Err(unsafe_io(&next, &e)),
        };
        if meta.file_type().is_symlink() {
            links += 1;
            if links > MAX_LINKS {
                return Err(UnsafeState::Unsafe(format!(
                    "{} has too many links",
                    path.display()
                )));
            }
            if meta.uid() != me && meta.uid() != 0 {
                return Err(UnsafeState::Unsafe(format!(
                    "{} is a link of another user (owner {}), who could point it elsewhere; \
                     keep Descant's state on a path only you can change",
                    next.display(),
                    meta.uid()
                )));
            }
            let target = fs::read_link(&next).map_err(|e| unsafe_io(&next, &e))?;
            for part in target.components().rev() {
                pending.push_front(PathBuf::from(part.as_os_str()));
            }
            continue;
        }
        check_above(&next, me)?;
        here = next;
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
    Err(UnsafeState::Unsafe(format!(
        "{} above the state directory can be changed by another user (owner {}, mode {:o}); \
         keep Descant's state under a directory only you can change, or set DESCANT_STATE_DIR",
        dir.display(),
        meta.uid(),
        meta.mode() & 0o7777
    )))
}

fn unsafe_io(path: &Path, e: &std::io::Error) -> UnsafeState {
    UnsafeState::Unsafe(format!("cannot check {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::{MustExist, StateDir};

    fn dirs() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let top = tempfile::tempdir().unwrap();
        let private = top.path().join("private");
        let open = top.path().join("open");
        std::fs::create_dir(&private).unwrap();
        std::fs::create_dir_all(open.join("deep")).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        (top, private, open)
    }

    fn refused(state: &StateDir) -> String {
        state
            .check_private(MustExist::Nothing)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn a_link_reached_through_a_link_is_followed_and_checked() {
        let (_top, private, open) = dirs();
        symlink(private.join("l2"), private.join("l1")).unwrap();
        symlink(open.join("deep"), private.join("l2")).unwrap();
        let said = refused(&StateDir::at(private.join("l1").join("state")));
        assert!(said.contains("open"), "{said}");
    }

    #[test]
    fn dot_dot_after_a_link_goes_where_the_kernel_goes() {
        let (_top, private, open) = dirs();
        symlink(open.join("deep"), private.join("x")).unwrap();
        // Lexically private/state, but the kernel resolves x/.. to open.
        let said = refused(&StateDir::at(private.join("x").join("..").join("state")));
        assert!(said.contains("open"), "{said}");
    }

    #[test]
    fn links_of_this_user_between_private_directories_pass() {
        let (top, private, _open) = dirs();
        let other = top.path().join("other");
        std::fs::create_dir(&other).unwrap();
        symlink(&other, private.join("to_other")).unwrap();
        StateDir::at(private.join("to_other").join("state"))
            .check_private(MustExist::Nothing)
            .unwrap();
    }

    #[test]
    fn what_must_exist_is_checked_in_the_same_lookup() {
        let (_top, private, _open) = dirs();
        let state = StateDir::at(private.join("state"));
        assert!(state.check_private(MustExist::Nothing).is_ok());
        assert_eq!(
            state.check_private(MustExist::Directory),
            Err(super::UnsafeState::Missing(private.join("state")))
        );
        std::fs::create_dir(state.root()).unwrap();
        std::fs::set_permissions(state.root(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(state.check_private(MustExist::Directory).is_ok());
        assert_eq!(
            state.check_private(MustExist::Socket),
            Err(super::UnsafeState::Missing(state.socket()))
        );
    }

    #[test]
    fn a_missing_directory_above_fails_what_must_exist() {
        let (_top, private, _open) = dirs();
        let state = StateDir::at(private.join("not_yet").join("state"));
        assert!(state.check_private(MustExist::Nothing).is_ok());
        assert_eq!(
            state.check_private(MustExist::Socket),
            Err(super::UnsafeState::Missing(private.join("not_yet")))
        );
    }

    #[test]
    fn creation_makes_each_missing_directory_private_and_follows_no_untrusted_path() {
        let (_top, private, open) = dirs();
        let state = StateDir::at(private.join("a").join("b").join("state"));
        state.create_private().unwrap();
        for dir in [
            private.join("a"),
            private.join("a/b"),
            private.join("a/b/state"),
        ] {
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{}", dir.display());
        }

        // A link in a directory others can change: nothing is made where it points.
        symlink(&private, open.join("link")).unwrap();
        let through = StateDir::at(open.join("link").join("made_here"));
        assert!(through.create_private().is_err());
        assert!(!private.join("made_here").exists());
    }
}
