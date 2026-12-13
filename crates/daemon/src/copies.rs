//! Writers' working copies (FEAT-004 design, "Writers' copies and leases"; D-011).
//!
//! A worker whose role may write starts in a copy of its own, made at its first start: a clone
//! of the team's repository with its Git directory apart, at `copies/<team>/<participant>/` in
//! the state directory. Every Git call on a copy goes through that copy's one queue, here a
//! mutex per copy, so that two calls on one copy never run at once; each is blocking, and is run
//! off the async threads.

use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use descant_domain::assignment::{CommitId as DomainCommit, WorkRefusal};
use descant_domain::ids::{ParticipantId, TeamId};
use descant_protocol::StateDir;
use descant_repo::{CommitId, Error, Git, Repository, WorkingCopy};
use rustix::fs::{AtFlags, Dir, Mode, OFlags, RenameFlags};
use rustix::io::Errno;

use crate::work::{Fetched, NotFetched};

/// The copies of this state directory, and the queue of each.
#[derive(Debug)]
pub(crate) struct Copies {
    state: StateDir,
    queues: Mutex<HashMap<Key, Arc<Mutex<()>>>>,
}

/// Which copy a queue is for: a writer's, or a team's verification copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Writer(ParticipantId),
    Verification(TeamId),
    /// The removal of a closed team's copies.
    Removal(TeamId),
}

/// The most uncommitted paths a `copy_dirty` refusal names.
const DIRTY_NAMED: usize = 10;

/// The file a killed Git leaves in a Git directory, which keeps every later Git call there from
/// writing the index.
const INDEX_GUARD: &str = "index.lock";

impl Copies {
    pub(crate) fn new(state: StateDir) -> Self {
        Self {
            state,
            queues: Mutex::new(HashMap::new()),
        }
    }

    /// Where the copy of `participant` in `team` is, whether or not it was made.
    pub(crate) fn of(&self, team: TeamId, participant: ParticipantId) -> WorkingCopy {
        Self::at(self.state.copy(team.get(), participant.get()))
    }

    /// Where `team`'s verification copy is, whether or not it was made.
    pub(crate) fn verification_copy(&self, team: TeamId) -> WorkingCopy {
        Self::at(self.state.verification_copy(team.get()))
    }

    /// The copy whose `git` and `tree` are in `dir`, made absolute.
    fn at(dir: PathBuf) -> WorkingCopy {
        let dir = if dir.is_absolute() {
            dir
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("/"))
                .join(dir)
        };
        WorkingCopy::new(dir.join("git"), dir.join("tree"))
            .expect("the copy's paths are made absolute")
    }

    /// The queue of `participant`'s copy.
    fn queue(&self, participant: ParticipantId) -> Arc<Mutex<()>> {
        self.queue_of(Key::Writer(participant))
    }

    fn queue_of(&self, key: Key) -> Arc<Mutex<()>> {
        let mut queues = self.queues.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(queues.entry(key).or_default())
    }

    /// Puts `team`'s verification copy at `commit` for a run (FEAT-004 design, "Verification",
    /// step 2): made as a writer's copy is if it is not there, whatever is uncommitted
    /// discarded, `commit` checked out detached, and every untracked file removed, ignored ones
    /// too unless `keep_ignored`. Blocking.
    ///
    /// # Errors
    ///
    /// What failed, in words.
    pub(crate) fn prepare_verification(
        &self,
        team: TeamId,
        repository: &Repository,
        commit: &CommitId,
        keep_ignored: bool,
    ) -> Result<WorkingCopy, String> {
        let queue = self.queue_of(Key::Verification(team));
        let _turn = queue.lock().unwrap_or_else(PoisonError::into_inner);
        let copy = self.verification_copy(team);
        let git = Git::default();
        let put = || -> Result<(), Error> {
            make_whole(repository, &copy)?;
            if git.resolve_in_copy(&copy, "HEAD")?.is_some() {
                git.reset_hard(&copy)?;
            }
            // Untracked files are removed before the checkout, which they could stand in the
            // way of, and after it, in case the candidate's own ignore rules differ.
            git.clean(&copy, keep_ignored)?;
            git.checkout_detached(&copy, commit)?;
            git.clean(&copy, keep_ignored)
        };
        put().map_err(|e| e.to_string())?;
        Ok(copy)
    }

    /// Makes `participant`'s copy from `repository` unless it was made whole: a clone with no
    /// checkout, then the repository's `HEAD` checked out detached (none for a repository with
    /// no commit yet). A copy counts as made once both steps succeeded; what an interrupted or
    /// failed making left is removed and the copy made again. Blocking.
    ///
    /// # Errors
    ///
    /// Why it could not be made, in words.
    pub(crate) fn make(
        &self,
        participant: ParticipantId,
        repository: &Repository,
        copy: &WorkingCopy,
    ) -> Result<(), String> {
        let queue = self.queue(participant);
        let _turn = queue.lock().unwrap_or_else(PoisonError::into_inner);
        make_whole(repository, copy).map_err(|e| e.to_string())
    }

    /// Prepares `participant`'s copy for a dispatch (design, step 2): whatever is uncommitted is
    /// discarded, then `branch` is made or moved to `base` and checked out. A copy that is not
    /// there is made first. Blocking.
    ///
    /// # Errors
    ///
    /// `copy_tampered` when the copy's Git settings are not Descant's; `copy_unusable` naming
    /// any other failure.
    pub(crate) fn prepare(
        &self,
        participant: ParticipantId,
        repository: &Repository,
        copy: &WorkingCopy,
        branch: &str,
        base: &CommitId,
    ) -> Result<Vec<String>, WorkRefusal> {
        let queue = self.queue(participant);
        let _turn = queue.lock().unwrap_or_else(PoisonError::into_inner);
        crate::test_hold_prepare();
        let git = Git::default();
        let refusal = |e: Error| match e {
            Error::CopyTampered(what) => WorkRefusal::CopyTampered(what.to_string()),
            e => WorkRefusal::CopyUnusable(e.to_string()),
        };
        make_whole(repository, copy).map_err(refusal)?;
        // The status names what is discarded; ignored files, which it does not list, go too.
        let discarded: Vec<String> = git
            .status(copy)
            .map_err(refusal)?
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        // A copy of a repository that had no commit has no `HEAD` to reset to.
        if git
            .resolve_in_copy(copy, "HEAD")
            .map_err(refusal)?
            .is_some()
        {
            git.reset_hard(copy).map_err(refusal)?;
        }
        git.clean(copy, false).map_err(refusal)?;
        git.checkout_branch(copy, branch, base).map_err(refusal)?;
        Ok(discarded)
    }

    /// Checks `participant`'s copy for a handback (design, "Handback and candidates"), then
    /// fetches its commit into the team's repository: the copy is clean, on `branch`, its
    /// `HEAD` read once and equal to the commit `named`, if one is, a descendant of `base` and
    /// neither `base` nor `previous`. The commit is fetched by its id into `<refs>/<commit id>`,
    /// and the paths it changed from `base` read there. Blocking.
    ///
    /// # Errors
    ///
    /// The refusal of the first check that fails, `copy_tampered` among them; a fault for any
    /// other failure of Git.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn hand_back(
        &self,
        participant: ParticipantId,
        repository: &Repository,
        copy: &WorkingCopy,
        branch: &str,
        base: &CommitId,
        previous: Option<&CommitId>,
        named: Option<&str>,
        refs: &str,
    ) -> Result<Fetched, NotFetched> {
        let queue = self.queue(participant);
        let _turn = queue.lock().unwrap_or_else(PoisonError::into_inner);
        let git = Git::default();
        let fault = |e: Error| match e {
            Error::CopyTampered(what) => {
                NotFetched::Refused(WorkRefusal::CopyTampered(what.to_string()))
            }
            e => NotFetched::Fault(e.to_string()),
        };
        let refused = |refusal: WorkRefusal| Err(NotFetched::Refused(refusal));
        let dirty = git.status(copy).map_err(fault)?;
        if !dirty.is_empty() {
            let named = dirty
                .iter()
                .take(DIRTY_NAMED)
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            return refused(WorkRefusal::CopyDirty(named));
        }
        if git.current_branch(copy).map_err(fault)?.as_deref() != Some(branch) {
            return refused(WorkRefusal::WrongBranch {
                expected: branch.to_owned(),
            });
        }
        // Read once: every later step is on this id, whatever the copy does meanwhile.
        let Some(head) = git.resolve_in_copy(copy, "HEAD").map_err(fault)? else {
            return refused(WorkRefusal::WrongBranch {
                expected: branch.to_owned(),
            });
        };
        let head_id = || DomainCommit::new(head.as_str()).expect("Git gives commit ids");
        if let Some(named) = named
            && git.resolve_in_copy(copy, named).map_err(fault)?.as_ref() != Some(&head)
        {
            return refused(WorkRefusal::NotHead { head: head_id() });
        }
        if !git.is_ancestor(copy, base, &head).map_err(fault)? {
            let base = DomainCommit::new(base.as_str()).expect("Git gives commit ids");
            return refused(WorkRefusal::NotDescendant { base });
        }
        if head == *base || previous == Some(&head) {
            return refused(WorkRefusal::NoChange(head_id()));
        }
        let reference = format!("{refs}/{head}");
        git.fetch_into(repository, copy, &head, &reference)
            .map_err(fault)?;
        // A kill here leaves the ref, named by its content, and no candidate: a retry fetches
        // it again unchanged.
        crate::crash_point("fetch");
        // Two paths that differ only in bytes that are not UTF-8 read as one text: recorded
        // once, at its first place in Git's order.
        let mut seen = std::collections::HashSet::new();
        let paths = git
            .changed_paths(repository, base, &head)
            .map_err(fault)?
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .filter(|path| seen.insert(path.clone()))
            .collect();
        Ok(Fetched {
            commit: head,
            reference,
            paths,
        })
    }

    /// Removes every copy of `team`, a closed team, with `copies/<team>/` itself (FEAT-004
    /// design, "Closing a team with work"), each in its queue, so that no Git call on it runs
    /// meanwhile; the copy of each worker in `kept`, one the store still records as running, is
    /// left, with `copies/<team>/`, for the sweep at the next start. The removal follows no
    /// symbolic link at any level and never leaves the state directory: every directory is
    /// opened without following a link, and everything in it is removed relative to that handle;
    /// a link is removed, not what it names. Blocking.
    ///
    /// # Errors
    ///
    /// What could not be removed, in words; what was removed stays removed.
    pub(crate) fn remove_team(
        &self,
        team: TeamId,
        kept: &HashSet<ParticipantId>,
    ) -> Result<(), String> {
        let copies = self.state.copies();
        let shown = |e: Errno| format!("{}: {e}", copies.display());
        let copies_fd = match rustix::fs::open(&copies, dir_flags(), Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(()),
            Err(Errno::NOTDIR | Errno::LOOP) => {
                return Err(format!(
                    "{} is not a directory of its own, so nothing in it is removed",
                    copies.display()
                ));
            }
            Err(e) => return Err(shown(e)),
        };
        let name = CString::new(team.get().to_string()).expect("a number has no NUL");
        let dir = copies.join(team.get().to_string());
        let shown = |e: Errno| format!("{}: {e}", dir.display());
        // One removal of a team at once: a removal moves what is deep in a copy up into the
        // team's directory, under names no other removal is to take.
        let removal = self.queue_of(Key::Removal(team));
        let _removing = removal.lock().unwrap_or_else(PoisonError::into_inner);
        let team_fd = match open_dir(&copies_fd, &name).map_err(shown)? {
            Opened::Dir(fd) => fd,
            Opened::Gone => return Ok(()),
            // A link, or a file, where the team's directory would be: only it goes.
            Opened::NotDir => return unlink(&copies_fd, &name, AtFlags::empty()).map_err(shown),
        };
        let mut left = false;
        for entry in names(&team_fd).map_err(shown)? {
            let key = match entry.to_str() {
                Ok("verify") => Some(Key::Verification(team)),
                Ok(n) => n.parse().ok().map(|p| Key::Writer(ParticipantId::new(p))),
                Err(_) => None,
            };
            if let Some(Key::Writer(p)) = key
                && kept.contains(&p)
            {
                eprintln!(
                    "descant daemon: the copy of worker {} of closed team {} is kept: the worker \
                     is still recorded as running; the next start removes it",
                    p.get(),
                    team.get()
                );
                left = true;
                continue;
            }
            let queue = key.map(|key| self.queue_of(key));
            let _turn = queue
                .as_ref()
                .map(|q| q.lock().unwrap_or_else(PoisonError::into_inner));
            remove_at(&team_fd, &entry).map_err(|e| {
                format!(
                    "removing {}: {e}",
                    dir.join(entry.to_string_lossy().as_ref()).display()
                )
            })?;
        }
        if left {
            return Ok(());
        }
        unlink(&copies_fd, &name, AtFlags::REMOVEDIR).map_err(shown)
    }

    /// Removes the index guard a killed Git left in the copy of a worker that is not running,
    /// at daemon start: the next dispatch resets the copy whatever else the kill left.
    pub(crate) fn remove_stale_guard(&self, team: TeamId, participant: ParticipantId) {
        let guard = self.of(team, participant).git_dir().join(INDEX_GUARD);
        match std::fs::remove_file(&guard) {
            Ok(()) => eprintln!(
                "descant daemon: removed the index guard a stopped Git left in the copy of \
                 worker {}",
                participant.get()
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => eprintln!(
                "descant daemon: removing {} from the copy of worker {}: {e}",
                INDEX_GUARD,
                participant.get()
            ),
        }
    }
}

/// How every directory in a removal is opened: as a directory, and never through a link.
fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

/// The names in the directory `dir`, without `.` and `..`.
fn names(dir: &OwnedFd) -> Result<Vec<CString>, Errno> {
    let mut names = Vec::new();
    for entry in Dir::read_from(dir)? {
        let name = entry?.file_name().to_owned();
        if name.as_bytes() != b"." && name.as_bytes() != b".." {
            names.push(name);
        }
    }
    Ok(names)
}

/// Removes `name` in the directory `dir`; an entry that no longer exists counts as removed.
fn unlink(dir: &OwnedFd, name: &CStr, flags: AtFlags) -> Result<(), Errno> {
    match rustix::fs::unlinkat(dir, name, flags) {
        Err(Errno::NOENT) => Ok(()),
        done => done,
    }
}

/// The most directories a removal holds open at once; a directory deeper than this below the
/// entry being removed is moved up beside it and removed from there, so that neither the open
/// files nor the stack grow with the depth of a tree.
const OPEN_AT_ONCE: usize = 64;

/// What [`open_dir`] found under a name.
enum Opened {
    /// A directory, opened, its owner able to read, write and enter it.
    Dir(OwnedFd),
    /// A file, a link or anything else that is not a directory.
    NotDir,
    /// Nothing.
    Gone,
}

/// Opens `name` in the directory `dir` as a directory, never through a link, and gives its
/// owner read, write and search on it when it lacks any of them, so that what is in it can be
/// listed and removed: a directory without them, as Go's module cache makes, is opened first
/// as a path, without following a link, and changed through that handle.
fn open_dir(dir: &OwnedFd, name: &CStr) -> Result<Opened, Errno> {
    let fd = match rustix::fs::openat(dir, name, dir_flags(), Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(Opened::Gone),
        Err(Errno::NOTDIR | Errno::LOOP) => return Ok(Opened::NotDir),
        Err(Errno::ACCESS) => {
            let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let path = match rustix::fs::openat(dir, name, flags, Mode::empty()) {
                Ok(fd) => fd,
                Err(Errno::NOENT) => return Ok(Opened::Gone),
                Err(Errno::NOTDIR | Errno::LOOP) => return Ok(Opened::NotDir),
                Err(e) => return Err(e),
            };
            let mode = rustix::fs::fstat(&path)?.st_mode;
            // The handle's own entry names the directory it opened, never a link.
            let own = format!("/proc/self/fd/{}", path.as_raw_fd());
            rustix::fs::chmod(own.as_str(), owner_full(mode))?;
            drop(path);
            match rustix::fs::openat(dir, name, dir_flags(), Mode::empty()) {
                Ok(fd) => fd,
                Err(Errno::NOENT) => return Ok(Opened::Gone),
                Err(Errno::NOTDIR | Errno::LOOP) => return Ok(Opened::NotDir),
                Err(e) => return Err(e),
            }
        }
        Err(e) => return Err(e),
    };
    let mode = rustix::fs::fstat(&fd)?.st_mode;
    if mode & 0o700 != 0o700 {
        match rustix::fs::fchmod(&fd, owner_full(mode)) {
            // Another user's directory, open already: what can be removed in it, is.
            Ok(()) | Err(Errno::PERM) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(Opened::Dir(fd))
}

/// `mode`'s permissions with the owner's read, write and search added.
fn owner_full(mode: u32) -> Mode {
    Mode::from_raw_mode((mode & 0o7777) | 0o700)
}

/// A directory open in a removal: its name in the directory above it, and the names in it not
/// yet removed.
struct Open {
    fd: OwnedFd,
    name: CString,
    left: Vec<CString>,
}

/// Removes `name` in the directory `base`: a directory with everything in it, each opened
/// without following a link and emptied relative to its own handle, or a file or a link alone.
/// The walk keeps its own stack of at most [`OPEN_AT_ONCE`] open directories; one deeper is
/// moved, without following a link, up into `base` under a name of its own and removed from
/// there in turn.
fn remove_at(base: &OwnedFd, name: &CStr) -> Result<(), Errno> {
    let mut pending = vec![name.to_owned()];
    let mut moved = 0_u64;
    while let Some(top) = pending.pop() {
        let fd = match open_dir(base, &top)? {
            Opened::Gone => continue,
            Opened::NotDir => {
                unlink(base, &top, AtFlags::empty())?;
                continue;
            }
            Opened::Dir(fd) => fd,
        };
        let left = names(&fd)?;
        let mut stack = vec![Open {
            fd,
            name: top,
            left,
        }];
        loop {
            let full = stack.len() >= OPEN_AT_ONCE;
            let Some(open) = stack.last_mut() else { break };
            let Some(child) = open.left.pop() else {
                let done = stack.pop().expect("the stack has a last");
                drop(done.fd);
                let above = stack.last().map_or(base, |o| &o.fd);
                unlink(above, &done.name, AtFlags::REMOVEDIR)?;
                continue;
            };
            match open_dir(&open.fd, &child)? {
                Opened::Gone => {}
                Opened::NotDir => unlink(&open.fd, &child, AtFlags::empty())?,
                Opened::Dir(fd) if full => {
                    drop(fd);
                    let to = move_up(&open.fd, &child, base, &mut moved)?;
                    pending.push(to);
                }
                Opened::Dir(fd) => {
                    let left = names(&fd)?;
                    stack.push(Open {
                        fd,
                        name: child,
                        left,
                    });
                }
            }
        }
    }
    Ok(())
}

/// Moves `name` in `dir` into `base` under a name no entry there has, and gives that name.
fn move_up(dir: &OwnedFd, name: &CStr, base: &OwnedFd, moved: &mut u64) -> Result<CString, Errno> {
    loop {
        *moved += 1;
        let to = CString::new(format!(".removing-{}", *moved)).expect("no NUL");
        match rustix::fs::renameat_with(dir, name, base, &to, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(to),
            Err(Errno::EXIST) => {}
            Err(e) => return Err(e),
        }
    }
}

/// The file beside a copy's `git` and `tree` that says it was made whole.
const MADE: &str = "made";

/// Makes `copy` from `repository` unless [`MADE`] says it was: removes what an earlier making
/// left, clones, checks out the repository's `HEAD` detached, and only then writes [`MADE`].
fn make_whole(repository: &Repository, copy: &WorkingCopy) -> Result<(), Error> {
    let made = copy
        .git_dir()
        .parent()
        .expect("a copy's Git directory is in its own directory")
        .join(MADE);
    if made.exists() {
        return Ok(());
    }
    for dir in [copy.git_dir(), copy.tree()] {
        // Not followed: a symbolic link in the tree is removed, not what it names.
        match std::fs::remove_dir_all(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::Io(e)),
        }
    }
    let git = Git::default();
    git.make_copy(repository, copy)?;
    // A kill here leaves a clone with no checkout, which the next making removes.
    crate::crash_point("clone");
    if let Some(head) = git.resolve(repository, "HEAD")? {
        git.checkout_detached(copy, &head)?;
    }
    std::fs::write(&made, "").map_err(Error::Io)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use rustix::process::{Resource, Rlimit};

    use super::*;

    /// A state directory and a directory beside it, outside it, with a file in it.
    fn world() -> (tempfile::TempDir, Copies, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let state = StateDir::at(root.path().join("state"));
        std::fs::create_dir_all(state.copies()).unwrap();
        let outside = root.path().join("outside");
        std::fs::create_dir_all(outside.join("inner")).unwrap();
        std::fs::write(outside.join("keep.txt"), "keep\n").unwrap();
        std::fs::write(outside.join("inner/keep.txt"), "keep\n").unwrap();
        (root, Copies::new(state), outside)
    }

    fn untouched(outside: &Path) {
        for file in ["keep.txt", "inner/keep.txt"] {
            assert_eq!(
                std::fs::read_to_string(outside.join(file)).unwrap(),
                "keep\n"
            );
        }
    }

    fn team(copies: &Copies) -> PathBuf {
        copies.state.copies().join("7")
    }

    #[test]
    fn a_removal_follows_no_link_at_any_level() {
        let (_root, copies, outside) = world();
        let team_dir = team(&copies);
        let tree = team_dir.join("5/tree");
        std::fs::create_dir_all(tree.join("sub/deeper")).unwrap();
        std::fs::write(tree.join("sub/deeper/file"), "x").unwrap();
        // A link in a tree, a link where a copy's Git directory is, a link where a copy is,
        // and a link to a file.
        symlink(&outside, tree.join("sub/out")).unwrap();
        symlink(&outside, team_dir.join("5/git")).unwrap();
        symlink(&outside, team_dir.join("6")).unwrap();
        symlink(outside.join("keep.txt"), tree.join("file-link")).unwrap();
        std::fs::create_dir_all(team_dir.join("verify/tree")).unwrap();
        symlink(outside.join("inner"), team_dir.join("verify/tree/in")).unwrap();

        copies.remove_team(TeamId::new(7), &HashSet::new()).unwrap();
        assert!(std::fs::symlink_metadata(&team_dir).is_err());
        assert!(copies.state.copies().is_dir());
        untouched(&outside);
    }

    #[test]
    fn a_link_where_the_team_directory_is_goes_alone() {
        let (_root, copies, outside) = world();
        symlink(&outside, team(&copies)).unwrap();
        copies.remove_team(TeamId::new(7), &HashSet::new()).unwrap();
        assert!(std::fs::symlink_metadata(team(&copies)).is_err());
        untouched(&outside);
    }

    #[test]
    fn copies_that_are_a_link_are_left_and_named() {
        let (root, _copies, outside) = world();
        let state = StateDir::at(root.path().join("other"));
        std::fs::create_dir_all(state.root()).unwrap();
        std::fs::create_dir_all(outside.join("7/5")).unwrap();
        symlink(&outside, state.copies()).unwrap();
        let copies = Copies::new(state);
        let refused = copies.remove_team(TeamId::new(7), &HashSet::new());
        assert!(refused.unwrap_err().contains("not a directory of its own"));
        assert!(outside.join("7/5").is_dir());
        untouched(&outside);
    }

    /// Set in the child process [`a_tree_thousands_of_levels_deep_is_removed`] runs itself in,
    /// so that its low limit on open files touches no other test.
    const DEEP_CHILD: &str = "DESCANT_TEST_DEEP_REMOVAL_CHILD";

    #[test]
    fn a_tree_thousands_of_levels_deep_is_removed() {
        if std::env::var_os(DEEP_CHILD).is_none() {
            let name = "copies::tests::a_tree_thousands_of_levels_deep_is_removed";
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--test-threads=1", "--nocapture"])
                .env(DEEP_CHILD, "1")
                .output()
                .unwrap();
            let shown = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success(),
                "{shown}{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                shown.contains("1 passed"),
                "the child ran the test: {shown}"
            );
            return;
        }
        let (_root, copies, outside) = world();
        let tree = team(&copies).join("5/tree");
        std::fs::create_dir_all(&tree).unwrap();
        // Built a level at a time relative to the level above, as a writer's relative `mkdir`
        // and `cd` would: no path of the whole depth is ever named.
        let mut fd = rustix::fs::open(&tree, dir_flags(), Mode::empty()).unwrap();
        for level in 0..5_000 {
            rustix::fs::mkdirat(&fd, "d", Mode::from_raw_mode(0o755)).unwrap();
            if level % 1_000 == 0 {
                let file = rustix::fs::openat(
                    &fd,
                    "f",
                    OFlags::CREATE | OFlags::WRONLY | OFlags::CLOEXEC,
                    Mode::from_raw_mode(0o644),
                )
                .unwrap();
                drop(file);
                symlink_at(&outside, &fd, "out");
            }
            fd = rustix::fs::openat(&fd, "d", dir_flags(), Mode::empty()).unwrap();
        }
        drop(fd);
        // Far fewer open files than levels, in this child alone: a removal that held one per
        // level would run out.
        let limit = rustix::process::getrlimit(Resource::Nofile);
        let low = Rlimit {
            current: Some(limit.maximum.map_or(512, |hard| hard.min(512))),
            maximum: limit.maximum,
        };
        rustix::process::setrlimit(Resource::Nofile, low).unwrap();
        copies.remove_team(TeamId::new(7), &HashSet::new()).unwrap();
        assert!(std::fs::symlink_metadata(team(&copies)).is_err());
        untouched(&outside);
    }

    fn symlink_at(target: &Path, dir: &OwnedFd, name: &str) {
        rustix::fs::symlinkat(target, dir, name).unwrap();
    }

    #[test]
    fn directories_without_the_owners_rights_are_removed() {
        use std::os::unix::fs::PermissionsExt;
        let (_root, copies, outside) = world();
        let tree = team(&copies).join("5/tree");
        let set = |path: &Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        // As Go's module cache leaves them: read and search, no write, a file in it, and in it
        // a directory with no rights at all, which holds a file too.
        let cache = tree.join("cache");
        std::fs::create_dir_all(cache.join("closed")).unwrap();
        std::fs::write(cache.join("file.go"), "package x\n").unwrap();
        std::fs::write(cache.join("closed/inner"), "x").unwrap();
        symlink(&outside, cache.join("out")).unwrap();
        set(&cache.join("closed"), 0o000);
        set(&cache, 0o555);
        let none = tree.join("none");
        std::fs::create_dir_all(&none).unwrap();
        set(&none, 0o000);
        // And a link to a directory outside that has no write right: it is not changed.
        set(&outside.join("inner"), 0o555);
        symlink(outside.join("inner"), tree.join("inner")).unwrap();

        copies.remove_team(TeamId::new(7), &HashSet::new()).unwrap();
        assert!(std::fs::symlink_metadata(team(&copies)).is_err());
        let mode = std::fs::metadata(outside.join("inner"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o555, "what a link names keeps its mode");
        set(&outside.join("inner"), 0o755);
        untouched(&outside);
    }

    #[test]
    fn the_copy_of_a_worker_still_running_is_kept_with_its_team_directory() {
        let (_root, copies, _outside) = world();
        let team_dir = team(&copies);
        for copy in ["5/tree", "6/tree", "verify/tree"] {
            std::fs::create_dir_all(team_dir.join(copy)).unwrap();
            std::fs::write(team_dir.join(copy).join("f"), "x").unwrap();
        }
        let kept = HashSet::from([ParticipantId::new(5)]);
        copies.remove_team(TeamId::new(7), &kept).unwrap();
        assert!(team_dir.join("5/tree/f").is_file());
        assert!(std::fs::symlink_metadata(team_dir.join("6")).is_err());
        assert!(std::fs::symlink_metadata(team_dir.join("verify")).is_err());
        // The next start's sweep, the worker ended.
        copies.remove_team(TeamId::new(7), &HashSet::new()).unwrap();
        assert!(std::fs::symlink_metadata(&team_dir).is_err());
    }
}
