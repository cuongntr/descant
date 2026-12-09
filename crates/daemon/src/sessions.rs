//! Attended sessions in the daemon (FEAT-003 design, "Attending"): who a session's call comes
//! from, registering it on its first call, and changing what it attends. Runs on the writer's
//! thread, as every call does.
//!
//! A session's call carries the registration key, read again from `attended.key` at each call
//! so that removal revokes it, and the session as its agent names it: by the agent's session id,
//! or, for Claude Code's MCP server, by the `claude` process it runs under. Any call registers
//! the session it names when the daemon does not know it yet, so no call has to come first. A
//! session first named by its process alone gets its session id at the next call that carries
//! both; a session with another id in the same process is the one that process runs now
//! (`/clear`, `/new`), and takes over what the earlier one attended.

use std::path::Path;

use descant_domain::authorize::Principal;
use descant_domain::batch::Batch;
use descant_domain::ids::{ParticipantId, SessionId};
use descant_domain::turn::AbandonCause;
use descant_protocol::{Credential, SessionCaller};
use descant_store::{Joined, NewSession, Process, Store, StoreError};

use crate::{crash_point, credential};

/// Who a session's call comes from: `None` when the key is missing or wrong, or the session
/// cannot be named. Registers the session when the daemon does not know it yet.
pub(crate) fn principal(
    store: &mut Store,
    key: &Path,
    caller: &SessionCaller,
) -> Result<Option<Principal>, StoreError> {
    if !key_matches(key, &caller.key) {
        return Ok(None);
    }
    let Some(session) = resolve(store, caller)? else {
        return Ok(None);
    };
    Ok(Some(Principal::Session {
        session,
        attends: store.attended_membership(session)?,
    }))
}

/// Whether `presented` is the key in the file `key`, compared in constant time. A missing,
/// unreadable or empty file matches nothing.
fn key_matches(key: &Path, presented: &Credential) -> bool {
    match std::fs::read_to_string(key) {
        Ok(text) if !text.trim().is_empty() => {
            credential::matches(presented, &credential::hash(&Credential::new(&text)))
        }
        Ok(_) | Err(_) => false,
    }
}

/// The session `caller` names, registered if new; `None` when it names none, or names a
/// process that does not run.
fn resolve(store: &mut Store, caller: &SessionCaller) -> Result<Option<SessionId>, StoreError> {
    let agent = caller.agent.name();
    let process = match caller.process {
        None => None,
        Some(pid) => match descant_supervisor::identity_of(pid) {
            Ok(Some(identity)) => Some(Process {
                pid: identity.pid,
                start: identity.start,
                boot: identity.boot,
            }),
            Ok(None) | Err(_) => return Ok(None),
        },
    };
    if let Some(id) = caller.session_id.as_deref() {
        if let Some(session) = store.open_session(agent, id)? {
            if let Some(process) = process {
                named_by_both(store, session, process, agent)?;
            }
            return Ok(Some(session));
        }
        // A late call of a session a new one took the place of in its process, which still
        // runs: it names no session, rather than a new one that would take the place back.
        if let Some(earlier) = store.succeeded_in(agent, id)?
            && runs(earlier)
        {
            return Ok(None);
        }
    }
    let session = match (caller.session_id.as_deref(), process) {
        (Some(id), Some(process)) => match store.session_of_process(agent, process)? {
            // Named by its process alone so far (Claude Code's server called first).
            Some((session, None)) => {
                store.set_agent_session(session, id)?;
                session
            }
            // Another session in the same process: that process runs this one now.
            Some((earlier, Some(_))) => succeed(store, caller, process, earlier)?,
            None => register(store, caller, Some(process))?,
        },
        (Some(_), None) => register(store, caller, None)?,
        (None, Some(process)) => match store.session_of_process(agent, process)? {
            Some((session, _)) => session,
            None => register(store, caller, Some(process))?,
        },
        (None, None) => return Ok(None),
    };
    Ok(Some(session))
}

/// `session`, named by its session id, is named with its `process` too. Named by its id alone
/// so far, it gets the process, which names it from then on, for its server and for a session
/// started anew there. A session named by that process alone so far was the same session; one
/// with another id is the one the process ran before it: either is joined to it.
fn named_by_both(
    store: &mut Store,
    session: SessionId,
    process: Process,
    agent: &str,
) -> Result<(), StoreError> {
    if store.session(session)?.is_none_or(|s| s.process.is_some()) {
        return Ok(());
    }
    let Some((other, named)) = store
        .session_of_process(agent, process)?
        .filter(|(other, _)| *other != session)
    else {
        return store.set_session_process(session, process);
    };
    let how = if named.is_some() {
        Joined::Succeeded
    } else {
        Joined::Same
    };
    let mut ending = Ending::default();
    if let Some(attended) = store.session(other)?.and_then(|s| s.attends) {
        ending.left_behind(store, attended, other)?;
    }
    store.join_sessions(session, process, other, how, &ending.batches)
}

/// Whether `process` runs: the same process, not another with its pid.
fn runs(process: Process) -> bool {
    matches!(
        descant_supervisor::identity_of(process.pid),
        Ok(Some(identity)) if identity.start == process.start && identity.boot == process.boot
    )
}

fn register(
    store: &mut Store,
    caller: &SessionCaller,
    process: Option<Process>,
) -> Result<SessionId, StoreError> {
    store.register_session(&NewSession {
        agent: caller.agent.name(),
        agent_session: caller.session_id.as_deref(),
        process,
        directory: &caller.directory,
        codex_home: caller.codex_home.as_deref(),
    })
}

/// The session `caller` names, which `process` runs now in `earlier`'s place: registered, it
/// attends what `earlier` attended, and `earlier` ends, all in one transaction with the end of
/// `earlier`'s open turn.
fn succeed(
    store: &mut Store,
    caller: &SessionCaller,
    process: Process,
    earlier: SessionId,
) -> Result<SessionId, StoreError> {
    let mut ending = Ending::default();
    if let Some(attended) = store.session(earlier)?.and_then(|s| s.attends) {
        ending.left_behind(store, attended, earlier)?;
    }
    crash_point("succeed");
    let session = store.succeed(
        earlier,
        &NewSession {
            agent: caller.agent.name(),
            agent_session: caller.session_id.as_deref(),
            process: Some(process),
            directory: &caller.directory,
            codex_home: caller.codex_home.as_deref(),
        },
        &ending.batches,
    )?;
    crash_point("succeeded");
    Ok(session)
}

/// `session` attends `participant`, a Human's, or nothing. The turns this leaves behind end
/// unfinished in the same transaction: the session's own in the team it leaves, and the open
/// turn of the session it takes `participant` from.
pub(crate) fn attend(
    store: &mut Store,
    session: SessionId,
    participant: Option<ParticipantId>,
) -> Result<(), StoreError> {
    let mut ending = Ending::default();
    let current = store.session(session)?.and_then(|s| s.attends);
    if let Some(left) = current
        && current != participant
    {
        ending.left_behind(store, left, session)?;
    }
    if let Some(target) = participant
        && let Some(other) = store.attended_by(target)?.filter(|o| *o != session)
    {
        ending.left_behind(store, target, other)?;
    }
    crash_point("attend");
    store.attend(session, participant, &ending.batches)?;
    crash_point("attended");
    Ok(())
}

/// `session` has ended for `why`, words of Descant's for the team's record: it stops
/// attending, and its open turn ends unfinished, in one transaction.
pub(crate) fn end(store: &mut Store, session: SessionId, why: &str) -> Result<(), StoreError> {
    let mut ending = Ending::default();
    if let Some(attended) = store.session(session)?.and_then(|s| s.attends) {
        ending.left_behind(store, attended, session)?;
    }
    store.end_session(session, why, &ending.batches)
}

/// The batches that end the turns a change of attendance leaves behind.
#[derive(Default)]
struct Ending {
    batches: Vec<Batch>,
}

impl Ending {
    /// Adds the end, unfinished because `session` left, of `participant`'s open turn if it is
    /// `session`'s.
    fn left_behind(
        &mut self,
        store: &Store,
        participant: ParticipantId,
        session: SessionId,
    ) -> Result<(), StoreError> {
        let Some(turn) = store.open_turn_of(participant)? else {
            return Ok(());
        };
        if turn.session() != Some(session) {
            return Ok(());
        }
        let id = turn.id();
        let offered = store.offered_in(id)?;
        let batch = turn
            .abandon(AbandonCause::SessionLeft)
            .return_batch(&offered)
            .map_err(|e| StoreError::Corrupt(format!("ending turn {}: {e:?}", id.get())))?;
        self.batches.push(batch);
        Ok(())
    }
}
