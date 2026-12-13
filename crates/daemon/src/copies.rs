//! Writers' working copies (FEAT-004 design, "Writers' copies and leases"; D-011).
//!
//! A worker whose role may write starts in a copy of its own, made at its first start: a clone
//! of the team's repository with its Git directory apart, at `copies/<team>/<participant>/` in
//! the state directory. Every Git call on a copy goes through that copy's one queue, here a
//! mutex per copy, so that two calls on one copy never run at once; each is blocking, and is run
//! off the async threads.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use descant_domain::assignment::{CommitId as DomainCommit, WorkRefusal};
use descant_domain::ids::{ParticipantId, TeamId};
use descant_protocol::StateDir;
use descant_repo::{CommitId, Error, Git, Repository, WorkingCopy};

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
    /// meanwhile. The removal follows no symbolic link and never leaves the state directory:
    /// `copies/` must be a directory of its own, not a link; a link in a copy is removed, not
    /// what it names. Blocking.
    ///
    /// # Errors
    ///
    /// What could not be removed, in words; what was removed stays removed.
    pub(crate) fn remove_team(&self, team: TeamId) -> Result<(), String> {
        let copies = self.state.copies();
        match std::fs::symlink_metadata(&copies) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "{} is not a directory of its own, so nothing in it is removed",
                    copies.display()
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", copies.display())),
        }
        let dir = copies.join(team.get().to_string());
        let meta = match std::fs::symlink_metadata(&dir) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        if !meta.is_dir() {
            // A link, or a file, where the team's directory would be: only it goes.
            return std::fs::remove_file(&dir).map_err(|e| format!("{}: {e}", dir.display()));
        }
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let name = entry.file_name();
            let key = match name.to_str() {
                Some("verify") => Some(Key::Verification(team)),
                Some(n) => n.parse().ok().map(|p| Key::Writer(ParticipantId::new(p))),
                None => None,
            };
            let queue = key.map(|key| self.queue_of(key));
            let _turn = queue
                .as_ref()
                .map(|q| q.lock().unwrap_or_else(PoisonError::into_inner));
            remove_unfollowed(&entry.path())?;
        }
        remove_unfollowed(&dir)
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

/// Removes `path`: a directory with everything in it, following no symbolic link (`std`'s
/// removal opens each directory without following one, and removes a link itself), or a file
/// or a link alone.
fn remove_unfollowed(path: &std::path::Path) -> Result<(), String> {
    let removed = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    removed.map_err(|e| format!("removing {}: {e}", path.display()))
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
