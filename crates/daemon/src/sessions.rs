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

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use descant_agents::Delivery;
use descant_domain::authorize::Principal;
use descant_domain::batch::Batch;
use descant_domain::ids::{AgentTurnId, ParticipantId, SessionId, TurnId};
use descant_domain::turn::{AbandonCause, Outcome, ReportedEnd};
use descant_protocol::{
    Credential, FaultArgs, InputFault, SessionAgent, SessionCaller, Settled, TurnEndArgs,
    TurnEnded, TurnOutcome, TurnStartArgs, TurnStarted,
};
use descant_store::{Joined, NewSession, Process, Store, StoreError};
use sha2::{Digest, Sha256};

use crate::waking::Wakes;
use crate::{crash_point, credential, delivery};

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
pub(crate) fn key_matches(key: &Path, presented: &Credential) -> bool {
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
        // Named by its process alone, as Claude Code's server names it: only a live process of
        // the agent it names, so no other process of the Human's stands in for a session.
        (None, Some(process)) if !runs_agent(process, caller.agent) => return Ok(None),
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

/// Whether `process` runs `agent`'s program. Only Claude Code names a session by its process
/// alone; its program is `claude`.
fn runs_agent(process: Process, agent: SessionAgent) -> bool {
    let identity = descant_supervisor::Identity {
        pid: process.pid,
        start: process.start,
        boot: process.boot,
    };
    agent == SessionAgent::ClaudeCode
        && matches!(
            descant_supervisor::program_of(identity),
            Ok(Some(program)) if program == descant_agents::claude_code::PROGRAM
        )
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

/// What the daemon keeps of attended sessions, beside the store: the registration key's file,
/// and whether each session is busy or idle, in memory, so every session is unknown when the
/// daemon starts (FEAT-003 design, "Busy or idle").
#[derive(Debug)]
pub(crate) struct Attended {
    /// `attended.key`, read again at each call of a session, so removal revokes it.
    pub(crate) key: PathBuf,
    activity: Mutex<HashMap<SessionId, Activity>>,
    /// Waiters and wake counts (FEAT-003 design, "Waking").
    pub(crate) wakes: Wakes,
    /// The latest input of each agent and event a hook or the pi extension could not read,
    /// since the daemon started (FEAT-003 design, RISK-003).
    faults: Mutex<std::collections::BTreeMap<(&'static str, String), String>>,
}

/// Whether a session's turn has started and not ended. A session the daemon has seen no turn
/// start or end of since it started is unknown: it has no activity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Activity {
    /// The turn the agent names so has started and not ended.
    Busy(String),
    Idle,
}

impl Attended {
    pub(crate) fn new(key: PathBuf) -> Self {
        Self {
            key,
            activity: Mutex::new(HashMap::new()),
            wakes: Wakes::default(),
            faults: Mutex::default(),
        }
    }

    /// `session`'s activity; `None` while it is unknown.
    pub(crate) fn activity(&self, session: SessionId) -> Option<Activity> {
        self.activities().get(&session).cloned()
    }

    /// The sessions idle now.
    pub(crate) fn idle(&self) -> Vec<SessionId> {
        self.activities()
            .iter()
            .filter(|(_, activity)| **activity == Activity::Idle)
            .map(|(session, _)| *session)
            .collect()
    }

    /// `session` has ended: it is unknown, and waking forgets it.
    pub(crate) fn forget(&self, session: SessionId) {
        self.set(session, None);
        self.wakes.forget(session);
    }

    /// An input of `agent` for `args.event` could not be read: it is the latest of that event.
    pub(crate) fn fault(&self, agent: SessionAgent, args: &FaultArgs) {
        crate::waking::lock(&self.faults)
            .insert((agent.name(), args.event.clone()), args.message.clone());
    }

    /// The latest input of each agent and event that could not be read, for `health`, without
    /// the agent's version, which `health` adds.
    pub(crate) fn faults(&self) -> Vec<InputFault> {
        crate::waking::lock(&self.faults)
            .iter()
            .map(|((agent, event), message)| InputFault {
                agent: (*agent).to_owned(),
                event: event.clone(),
                version: None,
                message: message.clone(),
            })
            .collect()
    }

    /// The agent reports `session` idle: so it is, if the daemon does not know its state. A
    /// session the daemon saw a turn of keeps what that turn showed, since a report can cross a
    /// turn's start on the way.
    pub(crate) fn reported_idle(&self, session: SessionId) {
        self.activities().entry(session).or_insert(Activity::Idle);
    }

    fn set(&self, session: SessionId, activity: Option<Activity>) {
        let mut activities = self.activities();
        match activity {
            Some(activity) => activities.insert(session, activity),
            None => activities.remove(&session),
        };
    }

    fn activities(&self) -> std::sync::MutexGuard<'_, HashMap<SessionId, Activity>> {
        self.activity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The mark of turn `turn`'s batch: shown to the agent with the batch, and looked for in the
/// session's transcript when the turn ends. Its nonce is derived from the Human's credential
/// hash, which no session reads, so no mark can be written before its batch is given.
fn mark(human: &[u8; 32], turn: TurnId) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"descant-batch");
    hasher.update(human);
    hasher.update(turn.get().to_be_bytes());
    let digest = hasher.finalize();
    let nonce = digest[..8].iter().fold(String::new(), |mut nonce, b| {
        let _ = write!(nonce, "{b:02x}");
        nonce
    });
    format!("descant-batch:{}:{nonce}", turn.get())
}

/// A turn of `session` started, as the agent names it `agent_turn`: the session is busy, its
/// open turn ends unfinished, as the agent's next turn shows the one before is over, and when
/// it attends a team with mail pending for the Human there, a turn is opened with that mail and
/// bound to `agent_turn`. Gives the batch to give the agent, with its mark.
pub(crate) fn turn_start(
    store: &mut Store,
    human: &[u8; 32],
    attended: &Attended,
    session: SessionId,
    args: &TurnStartArgs,
) -> Result<TurnStarted, StoreError> {
    let agent_turn = args.agent_turn.as_str();
    attended.set(session, Some(Activity::Busy(agent_turn.to_owned())));
    attended
        .wakes
        .turn_started(session, agent_turn, &args.wakes);
    let Some(participant) = store.session(session)?.and_then(|s| s.attends) else {
        return Ok(TurnStarted::default());
    };
    let Some((team, _)) = store.participant(participant)? else {
        return Ok(TurnStarted::default());
    };
    if let Some(open) = store.open_turn_of(participant)?
        && open.session() == Some(session)
    {
        let end = ReportedEnd {
            agent_turn: open.agent_turn().cloned(),
            outcome: Outcome::Interrupted,
            failure: None,
        };
        delivery::settle(store, team, participant, &end)?;
    }
    let Some(offered) = delivery::offer_attended(store, participant, session)? else {
        return Ok(TurnStarted::default());
    };
    crash_point("session_offer");
    delivery::bind(
        store,
        participant,
        offered.turn,
        AgentTurnId::new(agent_turn),
    )?;
    crash_point("session_bind");
    let mails: Vec<Delivery<'_>> = offered
        .mails
        .iter()
        .map(|mail| Delivery {
            mail: mail.mail,
            from: mail.from,
            from_role: &mail.from_role,
            redelivered: mail.redelivered,
            body: &mail.body,
            label: mail.label,
        })
        .collect();
    let batch = format!(
        "{}This batch's mark, for Descant: {}\n",
        descant_agents::batch_text(&mails),
        mark(human, offered.turn)
    );
    Ok(TurnStarted {
        batch: Some(batch),
        ..TurnStarted::default()
    })
}

/// A turn of `session` ended: the session is idle, and its open turn, when the end names it,
/// is settled. It completes only when the agent says so and its batch's mark is among `marks`,
/// those found in the session's transcript; without the mark it ends unfinished, its batch
/// given again. An end of a turn that held a batch and is no longer open is written to the
/// team's record and settles nothing; an end of a turn that held none does nothing.
pub(crate) fn turn_end(
    store: &mut Store,
    human: &[u8; 32],
    attended: &Attended,
    session: SessionId,
    args: &TurnEndArgs,
) -> Result<TurnEnded, StoreError> {
    // Only the end of the turn running makes the session idle: a late or repeated end of an
    // earlier one leaves it busy. An unknown session is idle from any end.
    let ends_current = !matches!(
        attended.activity(session),
        Some(Activity::Busy(current)) if current != args.agent_turn
    );
    if ends_current {
        attended.set(session, Some(Activity::Idle));
    }
    let nothing = TurnEnded {
        settled: Settled::Nothing,
    };
    let Some(participant) = store.session(session)?.and_then(|s| s.attends) else {
        return Ok(nothing);
    };
    let Some((team, _)) = store.participant(participant)? else {
        return Ok(nothing);
    };
    let agent_turn = AgentTurnId::new(&args.agent_turn);
    let open = store
        .open_turn_of(participant)?
        .filter(|turn| turn.session() == Some(session));
    let names_open = open
        .as_ref()
        .is_some_and(|turn| turn.agent_turn() == Some(&agent_turn));
    if open.is_none()
        && store
            .turn_bound_to(participant, &args.agent_turn)?
            .is_none()
    {
        return Ok(nothing);
    }
    if let Some(turn) = open
        && names_open
        && args.outcome == TurnOutcome::Completed
        && !args.marks.contains(&mark(human, turn.id()))
    {
        delivery::abandon(store, team, participant, AbandonCause::BatchNotSeen)?;
        return Ok(TurnEnded {
            settled: Settled::Unfinished,
        });
    }
    let end = ReportedEnd {
        agent_turn: Some(agent_turn),
        outcome: match args.outcome {
            TurnOutcome::Completed => Outcome::Completed,
            TurnOutcome::Interrupted => Outcome::Interrupted,
        },
        failure: None,
    };
    let settled = match delivery::settle(store, team, participant, &end)? {
        delivery::Settled::Completed => Settled::Completed,
        // An attended session's ends name no provider failure: none holds its participant.
        delivery::Settled::Unfinished | delivery::Settled::Held(_) => Settled::Unfinished,
        delivery::Settled::Stray => Settled::Stray,
    };
    Ok(TurnEnded { settled })
}

/// Ends every open session whose process no longer runs, as its end would: its open turn ends
/// unfinished, and it is unknown again.
pub(crate) fn sweep_gone(store: &mut Store, attended: &Attended) -> Result<(), StoreError> {
    for (session, process) in store.open_sessions_with_process()? {
        if !runs(process) {
            end(store, session, "its process ended")?;
            attended.forget(session);
        }
    }
    Ok(())
}

/// `session` ended for `why`, as [`end`], and is unknown from then on.
pub(crate) fn ended(
    store: &mut Store,
    attended: &Attended,
    session: SessionId,
    why: &str,
) -> Result<(), StoreError> {
    end(store, session, why)?;
    attended.forget(session);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(agent_turn: &str) -> TurnStartArgs {
        TurnStartArgs {
            agent_turn: agent_turn.to_owned(),
            wakes: Vec::new(),
        }
    }
    use descant_protocol::TurnOutcome;

    /// A session is unknown until a turn of it starts or ends, busy from a start to its end,
    /// and unknown again once it has ended.
    #[test]
    fn a_session_is_busy_from_a_turn_start_to_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("state.db")).unwrap();
        let attended = Attended::new(dir.path().join("attended.key"));
        let session = store
            .register_session(&NewSession {
                agent: "codex",
                agent_session: Some("a"),
                process: None,
                directory: "/work",
                codex_home: None,
            })
            .unwrap();
        let human = [7; 32];
        assert_eq!(attended.activity(session), None);
        turn_start(&mut store, &human, &attended, session, &start("t1")).unwrap();
        assert_eq!(
            attended.activity(session),
            Some(Activity::Busy("t1".into()))
        );
        // A late end of another turn leaves it busy.
        let late = TurnEndArgs {
            agent_turn: "t0".into(),
            outcome: TurnOutcome::Completed,
            marks: Vec::new(),
        };
        turn_end(&mut store, &human, &attended, session, &late).unwrap();
        assert_eq!(
            attended.activity(session),
            Some(Activity::Busy("t1".into()))
        );
        let end = TurnEndArgs {
            agent_turn: "t1".into(),
            outcome: TurnOutcome::Completed,
            marks: Vec::new(),
        };
        let ended_turn = turn_end(&mut store, &human, &attended, session, &end).unwrap();
        assert_eq!(ended_turn.settled, Settled::Nothing);
        assert_eq!(attended.activity(session), Some(Activity::Idle));
        ended(&mut store, &attended, session, "it ended").unwrap();
        assert_eq!(attended.activity(session), None);
    }

    #[test]
    fn an_idle_report_makes_only_an_unknown_session_idle() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("state.db")).unwrap();
        let attended = Attended::new(dir.path().join("attended.key"));
        let session = store
            .register_session(&NewSession {
                agent: "pi",
                agent_session: Some("a"),
                process: None,
                directory: "/work",
                codex_home: None,
            })
            .unwrap();
        attended.reported_idle(session);
        assert_eq!(attended.activity(session), Some(Activity::Idle));
        turn_start(&mut store, &[7; 32], &attended, session, &start("t1")).unwrap();
        // A report that crossed the turn's start on the way leaves it busy.
        attended.reported_idle(session);
        assert_eq!(
            attended.activity(session),
            Some(Activity::Busy("t1".into()))
        );
    }

    #[test]
    fn a_mark_names_its_turn_and_differs_by_turn_and_human() {
        let one = mark(&[1; 32], TurnId::new(5));
        assert!(one.starts_with("descant-batch:5:") && one.len() == "descant-batch:5:".len() + 16);
        assert_ne!(one, mark(&[1; 32], TurnId::new(6)));
        assert_ne!(one, mark(&[2; 32], TurnId::new(5)));
        assert_eq!(
            descant_agents::hooks::marks_in(&one),
            std::slice::from_ref(&one)
        );
    }
}
