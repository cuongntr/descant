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

use descant_domain::assignment::WorkRefusal;
use descant_domain::ids::{ParticipantId, TeamId};
use descant_protocol::StateDir;
use descant_repo::{CommitId, Error, Git, Repository, WorkingCopy};

/// The copies of this state directory, and the queue of each.
#[derive(Debug)]
pub(crate) struct Copies {
    state: StateDir,
    queues: Mutex<HashMap<ParticipantId, Arc<Mutex<()>>>>,
}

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
        let dir = self.state.copy(team.get(), participant.get());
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
        let mut queues = self.queues.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(queues.entry(participant).or_default())
    }

    /// Makes `participant`'s copy from `repository` unless it was made: a clone with no
    /// checkout, then the repository's `HEAD` checked out detached (none for a repository with
    /// no commit yet). Blocking.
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
        if copy.git_dir().exists() {
            return Ok(());
        }
        make(repository, copy).map_err(|e| e.to_string())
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
        let git = Git::default();
        let refusal = |e: Error| match e {
            Error::CopyTampered(what) => WorkRefusal::CopyTampered(what.to_string()),
            e => WorkRefusal::CopyUnusable(e.to_string()),
        };
        if !copy.git_dir().exists() {
            make(repository, copy).map_err(refusal)?;
        }
        let discarded: Vec<String> = git
            .status(copy)
            .map_err(refusal)?
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        if !discarded.is_empty() {
            git.reset_hard(copy).map_err(refusal)?;
            git.clean(copy, false).map_err(refusal)?;
        }
        git.checkout_branch(copy, branch, base).map_err(refusal)?;
        Ok(discarded)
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

/// Clones `repository` into `copy` and checks out its `HEAD` detached.
fn make(repository: &Repository, copy: &WorkingCopy) -> Result<(), Error> {
    let git = Git::default();
    git.make_copy(repository, copy)?;
    if let Some(head) = git.resolve(repository, "HEAD")? {
        git.checkout_detached(copy, &head)?;
    }
    Ok(())
}
