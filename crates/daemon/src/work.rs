//! The work calls (FEAT-004 design, "The assignment lifecycle", "Tools and commands"):
//! `create_assignment`, `dispatch`, `ask`, `answer`, `hand_back`, `verify`, `decide`, `abandon`,
//! `reclaim` and `assignments`, on the writer's thread.
//!
//! Each is decided in `domain::assignment` against the team's score and members (INV-003), and
//! each transition is written with its notices in one store transaction; a refusal is appended
//! to the team's record before the reply, as any refusal within a team is. Git is reached only
//! through `repo`, in the team's repository the team was founded in, and in writers' copies
//! (`copies`): a writable dispatch is two transactions with its copy's preparation between them,
//! off the writer's thread (design, "Writers' copies and leases"), and a writable handback
//! checks the copy and fetches its commit there before its one transaction (design, "Handback
//! and candidates").

use std::path::Path;

use descant_domain::assignment::{
    self, AcceptFacts, Act, Actor, Assignment, CommitId, Decision, Event, Handback, LeaseState,
    Reason, Scope, State, Transition, Work, WorkRefusal,
};
use descant_domain::authorize::{Member, Membership};
use descant_domain::ids::{AssignmentId, EventId, LeaseId, ParticipantId, TeamId};
use descant_domain::mail::Body;
use descant_domain::score::{Isolation, Right, Score};
use descant_protocol::{
    AbandonArgs, AssignmentCreated, AssignmentEvent, AssignmentStatus, AssignmentText, Assignments,
    AssignmentsArgs, Call, CreateAssignmentArgs, DecideArgs, DecisionKind, DispatchArgs,
    Dispatched, HandBackArgs, MailText, NoticeSent, ReclaimArgs, Response, Transitioned,
    VerificationQueued, VerificationRun, VerifyArgs, rpc_error,
};
use descant_repo::{Git, Repository};
use descant_store::{
    ASSIGNMENT_PAGE, AssignmentEntry, NewAssignment, RecordKind, RunEntry, Store, StoreError, Write,
};

use crate::calls::{Served, internal};
use crate::copies::Copies;
use crate::crash_point;

/// The most events an assignment's history gives.
const HISTORY_PAGE: u32 = 10_000;

/// What a work call needs of its team: the call, the caller's membership, the team's rules and
/// members.
pub(crate) struct WorkCall<'a> {
    pub(crate) id: u64,
    pub(crate) call: &'a Call,
    pub(crate) membership: &'a Membership,
    pub(crate) score: &'a Score,
    pub(crate) members: &'a [Member],
}

impl WorkCall<'_> {
    fn team(&self) -> assignment::Team<'_> {
        assignment::Team {
            score: self.score,
            members: self.members,
        }
    }

    fn actor(&self) -> Actor {
        let me = self
            .members
            .iter()
            .find(|m| m.id == self.membership.participant)
            .expect("the caller is a member of its team");
        Actor::from(me)
    }

    fn invalid(&self, message: impl Into<String>) -> Served {
        Served::Answer(Response::fault(
            Some(self.id),
            rpc_error::INVALID_PARAMS,
            message,
        ))
    }

    /// Appends `refusal` to the team's record, then answers it.
    fn refuse(&self, store: &mut Store, refusal: &WorkRefusal) -> Result<Served, StoreError> {
        refuse_as(
            store,
            self.id,
            self.membership.team,
            self.membership.participant,
            self.call.method(),
            refusal,
        )
    }
}

/// Appends `refusal` of call `id`, `method`, by `caller` in `team`, to the team's record, then
/// answers it.
pub(crate) fn refuse_as(
    store: &mut Store,
    id: u64,
    team: TeamId,
    caller: ParticipantId,
    method: &str,
    refusal: &WorkRefusal,
) -> Result<Served, StoreError> {
    let code = descant_protocol::Refusal::from(refusal);
    // The refusal's words name acts, states, ids and paths, never a text of the caller's.
    let detail = format!("{}: {method}: {refusal}", code.code());
    store.append_record(team, Some(caller), RecordKind::Refusal, &detail)?;
    Ok(Served::Answer(Response::refused(
        Some(id),
        code,
        refusal.to_string(),
    )))
}

/// The ref that keeps assignment `a`'s base reachable in the team's repository.
fn base_ref(team: TeamId, a: AssignmentId) -> String {
    format!("refs/descant/{}/{}/base", team.get(), a.get())
}

/// The team's repository, as it was recorded when the team was founded.
pub(crate) fn repository(store: &Store, team: TeamId) -> Result<Option<Repository>, StoreError> {
    Ok(store
        .team_repository(team)?
        .and_then(|(top, git_dir)| Repository::new(top, git_dir).ok()))
}

/// Keeps `base` reachable by assignment `a`'s ref, or says why it could not.
fn keep_base(
    repository: &Repository,
    team: TeamId,
    a: AssignmentId,
    base: &CommitId,
) -> Result<(), String> {
    descant_repo::CommitId::parse(base.as_str())
        .ok_or_else(|| "not a commit id".to_owned())
        .and_then(|commit| {
            Git::default()
                .keep_ref(repository, &base_ref(team, a), &commit)
                .map_err(|e| e.to_string())
        })
}

/// `create_assignment`.
pub(crate) fn create(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &CreateAssignmentArgs,
) -> Result<Served, StoreError> {
    let actor = work.actor();
    if let Err(refusal) = assignment::create(work.team(), &actor) {
        return work.refuse(store, &refusal);
    }
    let team = work.membership.team;
    let Some(repository) = repository(store, team)? else {
        return work.refuse(store, &WorkRefusal::NotARepository);
    };
    if args.outcome.as_str().trim().is_empty() {
        return Ok(work.invalid("an assignment needs an outcome: what it asks for, in words"));
    }
    let what = if args.writable {
        match Scope::new(args.scope.iter().map(String::as_str)) {
            Ok(scope) => Work::Writable(scope),
            Err(e) => return Ok(work.invalid(e.to_string())),
        }
    } else if args.scope.is_empty() {
        Work::ReadOnly
    } else {
        return Ok(work.invalid(
            "a read-only assignment takes no scope; set `writable` for one that changes paths",
        ));
    };
    // A revision is one line of text: a control character, a NUL among them, names nothing
    // and is not given to Git.
    if args.base.is_empty() || args.base.chars().any(char::is_control) {
        return Ok(
            work.invalid("`base` must be a revision the team's repository resolves to a commit")
        );
    }
    let base = match Git::default().resolve(&repository, &args.base) {
        Ok(Some(commit)) => commit,
        Ok(None) => {
            return Ok(work.invalid(format!(
                "`{}` names no commit in the team's repository {}",
                args.base,
                repository.toplevel().display()
            )));
        }
        Err(e) => {
            return Ok(Served::Answer(internal(
                work.id,
                &format!("Git, in the team's repository: {e}"),
            )));
        }
    };
    let Some(base) = CommitId::new(base.as_str()) else {
        return Ok(Served::Answer(internal(
            work.id,
            "Git gave a commit id Descant does not read",
        )));
    };
    let outcome = Body::new(args.outcome.as_str());
    let (a, _) = store.create_assignment(&NewAssignment {
        team,
        creator: actor.id,
        outcome: &outcome,
        base: &base,
        work: &what,
    })?;
    // A kill here leaves the assignment and its event, written together, and no ref yet: the
    // dispatch keeps it.
    crash_point("create");
    // Not fatal here: the assignment stands, and its dispatch keeps the ref, or is refused.
    if let Err(e) = keep_base(&repository, team, a, &base) {
        eprintln!(
            "descant daemon: keeping the base of assignment {} in the team's repository: {e}",
            a.get()
        );
    }
    Ok(Served::Answer(Response::result(
        work.id,
        &AssignmentCreated {
            assignment: a.get(),
            base: base.as_str().to_owned(),
        },
    )))
}

/// `dispatch` to `to`, whom `authorize` found in the team.
pub(crate) fn dispatch(
    store: &mut Store,
    work: &WorkCall<'_>,
    to: ParticipantId,
    args: &DispatchArgs,
) -> Result<Served, StoreError> {
    let actor = work.actor();
    let team = work.membership.team;
    if let Err(refusal) = assignment::may(work.team(), &actor, Right::Dispatch, Act::Dispatch) {
        return work.refuse(store, &refusal);
    }
    let id = AssignmentId::new(args.assignment);
    let Some(a) = store.assignment(team, id)? else {
        return work.refuse(store, &WorkRefusal::UnknownAssignment(args.assignment));
    };
    let assignee = work
        .members
        .iter()
        .find(|m| m.id == to)
        .expect("`authorize` found the assignee among the members");
    let transition = match assignment::dispatch(work.team(), &actor, &a, assignee) {
        Ok(transition) => transition,
        Err(refusal) => return work.refuse(store, &refusal),
    };
    let repository = repository(store, team)?;
    // A dispatched assignment's base must stay reachable (RISK-003): without its ref, no
    // dispatch.
    if let Some(repository) = &repository
        && let Err(e) = keep_base(repository, team, a.id, &a.base)
    {
        return Ok(Served::Answer(Response::fault(
            Some(work.id),
            rpc_error::INTERNAL,
            format!(
                "the base of assignment {} could not be kept in the team's repository: {e}",
                a.id.get()
            ),
        )));
    }
    if let Work::Writable(_) = a.work {
        let Some(repository) = repository else {
            return work.refuse(store, &WorkRefusal::NotARepository);
        };
        return take_lease(store, work, &a, assignee, transition, repository);
    }
    let event = store.write_transition(&Write {
        team,
        assignment: a.id,
        actor: Some(actor.id),
        sender: None,
        read: a.state,
        transition: &transition,
        lease: None,
        reference: None,
        run_end: None,
    })?;
    // A kill here leaves the dispatch and its notice, written together: a caller that asks
    // again is refused `wrong_state`, and `assignments` shows it dispatched.
    crash_point("dispatch");
    dispatched(store, work.id, a.id, to, event)
}

/// A writable dispatch whose lease is taken, preparing: its copy is prepared next, outside the
/// writer's thread, in that copy's queue, and the dispatch is then finished by
/// [`finish_dispatch`] (FEAT-004 design, "Writers' copies and leases", step 2).
#[derive(Debug)]
pub(crate) struct Preparing {
    /// The call's id.
    pub(crate) id: u64,
    team: TeamId,
    /// The dispatcher.
    caller: ParticipantId,
    method: &'static str,
    assignment: AssignmentId,
    /// The assignee, whose copy is prepared.
    pub(crate) to: ParticipantId,
    transition: Transition,
    lease: LeaseId,
    pub(crate) repository: Repository,
    /// The branch the copy is put on.
    pub(crate) branch: String,
    /// The assignment's base, where the branch starts.
    pub(crate) base: descant_repo::CommitId,
}

impl Preparing {
    /// The team of the assignment.
    pub(crate) fn team(&self) -> TeamId {
        self.team
    }
}

/// Step 1 of a writable dispatch: takes the lease as preparing, in a transaction that writes
/// nothing else, or refuses with nothing changed outside the store.
fn take_lease(
    store: &mut Store,
    work: &WorkCall<'_>,
    a: &Assignment,
    assignee: &Member,
    transition: Transition,
    repository: Repository,
) -> Result<Served, StoreError> {
    let team = work.membership.team;
    let Some(base) = descant_repo::CommitId::parse(a.base.as_str()) else {
        return Ok(Served::Answer(internal(
            work.id,
            "the assignment's base is not a commit id Git takes",
        )));
    };
    let level = work
        .score
        .role(&assignee.role)
        .map_or(Isolation::None, |role| role.isolation);
    let lease = match store.take_lease(team, a.id, assignee.id, level, work.score.max_writers()) {
        Ok(lease) => lease,
        Err(StoreError::Work(refusal)) => return work.refuse(store, &refusal),
        Err(e) => return Err(e),
    };
    // A kill here leaves the lease preparing, and the copy as it was: the next start releases
    // the lease.
    crash_point("lease");
    Ok(Served::Prepare(Preparing {
        id: work.id,
        team,
        caller: work.membership.participant,
        method: work.call.method(),
        assignment: a.id,
        to: assignee.id,
        transition,
        lease,
        repository,
        branch: assignment::branch(&team.get().to_string(), a.id),
        base,
    }))
}

/// Step 3 of a writable dispatch, once its copy was `prepared` (with the paths discarded from
/// it) or not: makes the lease live and the assignment dispatched with its notice, in one
/// transaction that checks the lease is still preparing; or releases the lease with an event
/// naming the cause and refuses the dispatch.
pub(crate) fn finish_dispatch(
    store: &mut Store,
    p: &Preparing,
    prepared: Result<Vec<String>, WorkRefusal>,
) -> Result<Served, StoreError> {
    // The team closed while the copy was prepared: its closing released the lease and abandoned
    // the assignment, and the copy, made perhaps after the closing's removal looked, goes now.
    if let Some(team) = store
        .teams()?
        .into_iter()
        .find(|t| t.id == p.team && t.closed)
    {
        let refusal = descant_domain::authorize::Refusal::TeamClosed(team.name);
        let response = Response::refused(Some(p.id), (&refusal).into(), refusal.to_string());
        return Ok(Served::DispatchClosed {
            response,
            team: p.team,
        });
    }
    let discarded = match prepared {
        Ok(discarded) => discarded,
        Err(refusal) => {
            release(store, p.team, p.assignment, p.lease, &refusal.to_string())?;
            // A kill here leaves the lease released: the dispatch was refused.
            crash_point("released");
            return refuse_as(store, p.id, p.team, p.caller, p.method, &refusal);
        }
    };
    let mut transition = p.transition.clone();
    let scope = match &p.transition.event {
        Event::Dispatched { scope, .. } => scope.clone(),
        _ => Vec::new(),
    };
    transition.event = Event::Dispatched {
        to: p.to,
        branch: Some(p.branch.clone()),
        scope,
        discarded,
    };
    let written = store.write_transition(&Write {
        team: p.team,
        assignment: p.assignment,
        actor: Some(p.caller),
        sender: None,
        read: State::Created,
        transition: &transition,
        lease: Some(p.lease),
        reference: None,
        run_end: None,
    });
    let event = match written {
        Ok(event) => event,
        // The assignment moved while its copy was prepared, as when it was abandoned: the
        // lease, if still preparing, is released, and the dispatch refused for its state.
        Err(StoreError::Stale(_)) => {
            let cause = "the assignment changed while its copy was prepared";
            release(store, p.team, p.assignment, p.lease, cause)?;
            let state = store
                .assignment(p.team, p.assignment)?
                .map_or(State::Abandoned, |a| a.state);
            let refusal = WorkRefusal::WrongState {
                act: Act::Dispatch,
                state,
            };
            return refuse_as(store, p.id, p.team, p.caller, p.method, &refusal);
        }
        Err(e) => return Err(e),
    };
    // A kill here leaves the dispatch, its live lease and its notice, written together.
    crash_point("dispatch");
    dispatched(store, p.id, p.assignment, p.to, event)
}

/// The answer to a dispatch written as `event`: its notice, offered to `to`.
fn dispatched(
    store: &Store,
    id: u64,
    a: AssignmentId,
    to: ParticipantId,
    event: EventId,
) -> Result<Served, StoreError> {
    let notice = store.notice_of(event, to)?;
    let response = Response::result(
        id,
        &Dispatched {
            assignment: a.get(),
            to: to.get(),
            notice: notice.map(descant_domain::ids::MailId::get),
        },
    );
    Ok(match notice {
        Some(_) => Served::Deliver(response, vec![to]),
        None => Served::Answer(response),
    })
}

/// Releases `lease` of assignment `a`, Descant acting, with an event naming `cause` and no
/// notice, if it is still preparing; otherwise nothing.
pub(crate) fn release(
    store: &mut Store,
    team: TeamId,
    a: AssignmentId,
    lease: LeaseId,
    cause: &str,
) -> Result<(), StoreError> {
    if store.lease(lease)?.state != LeaseState::Preparing {
        return Ok(());
    }
    let Some(read) = store.assignment(team, a)? else {
        return Ok(());
    };
    let transition = assignment::lease_released(&read, lease, cause.to_owned());
    store.write_transition(&Write {
        team,
        assignment: a,
        actor: None,
        sender: None,
        read: read.state,
        transition: &transition,
        lease: None,
        reference: None,
        run_end: None,
    })?;
    Ok(())
}

/// At daemon start: every preparing lease is released, the dispatch that took it never having
/// finished; each holder's copy, whose worker does not run yet, loses the index guard a killed
/// Git may have left (design, "Writers' copies and leases").
pub(crate) fn release_preparing(store: &mut Store, copies: &Copies) -> Result<(), StoreError> {
    for (team, lease) in store.preparing_leases()? {
        release(
            store,
            team,
            lease.assignment,
            lease.id,
            "the daemon stopped before the dispatch finished",
        )?;
        eprintln!(
            "descant daemon: released lease {} of assignment {}, whose dispatch the daemon's \
             stop interrupted",
            lease.id.get(),
            lease.assignment.get()
        );
        let running = store
            .worker(lease.holder)?
            .is_some_and(|w| w.process.is_some());
        if !running {
            copies.remove_stale_guard(team, lease.holder);
        }
    }
    Ok(())
}

/// An act on assignment `number`: decided by `domain` first from the caller's role alone, so
/// that one that may not learns nothing of the team's assignments; then `invalid`, the params'
/// fault, if any; then `decide` on the assignment as the store holds it. The transition is
/// written with its notices in one transaction, and each recipient may then be offered them.
fn on_assignment(
    store: &mut Store,
    work: &WorkCall<'_>,
    act: Act,
    number: u64,
    invalid: Option<&str>,
    decide: impl FnOnce(&Actor, &Assignment) -> Result<Transition, WorkRefusal>,
) -> Result<Served, StoreError> {
    let actor = work.actor();
    if let Err(refusal) = assignment::may_act(work.team(), &actor, act) {
        return work.refuse(store, &refusal);
    }
    if let Some(message) = invalid {
        return Ok(work.invalid(message));
    }
    let team = work.membership.team;
    let Some(a) = store.assignment(team, AssignmentId::new(number))? else {
        return work.refuse(store, &WorkRefusal::UnknownAssignment(number));
    };
    let transition = match decide(&actor, &a) {
        Ok(transition) => transition,
        Err(refusal) => return work.refuse(store, &refusal),
    };
    let event = store.write_transition(&Write {
        team,
        assignment: a.id,
        actor: Some(actor.id),
        sender: None,
        read: a.state,
        transition: &transition,
        lease: None,
        reference: None,
        run_end: None,
    })?;
    // A kill here leaves the transition and its notices, written together: the caller that
    // asks again is refused `wrong_state`, or, for a question or an answer, makes another.
    crash_point(match act {
        Act::Ask => "ask",
        Act::Answer => "answer",
        Act::HandBack => "hand_back",
        Act::Decide => "decide",
        Act::Abandon => "abandon",
        Act::Create | Act::Dispatch | Act::Verify | Act::Reclaim | Act::List => "work",
    });
    transitioned(store, work.id, a.id, &transition, event, None)
}

/// The answer to a transition written as `event`: its notices, each recipient then offered
/// them; `candidate`, the number a writable handback recorded.
fn transitioned(
    store: &Store,
    id: u64,
    a: AssignmentId,
    transition: &Transition,
    event: EventId,
    candidate: Option<u32>,
) -> Result<Served, StoreError> {
    let mut notices = Vec::new();
    let mut recipients = Vec::new();
    for &to in &transition.notices {
        if let Some(mail) = store.notice_of(event, to)? {
            notices.push(NoticeSent {
                to: to.get(),
                mail: mail.get(),
            });
            recipients.push(to);
        }
    }
    let response = Response::result(
        id,
        &Transitioned {
            assignment: a.get(),
            state: transition.next.into(),
            event: event.get(),
            candidate,
            notices,
        },
    );
    Ok(Served::Deliver(response, recipients))
}

/// The fault of an empty text, which `what` names.
fn empty(text: &MailText, what: &'static str) -> Option<&'static str> {
    text.as_str().trim().is_empty().then_some(what)
}

/// `ask`, by the assignee.
pub(crate) fn ask(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &AssignmentText,
) -> Result<Served, StoreError> {
    let invalid = empty(
        &args.text,
        "a question needs a text: what you ask, in words",
    );
    on_assignment(
        store,
        work,
        Act::Ask,
        args.assignment,
        invalid,
        |actor, a| assignment::ask(work.team(), actor, a, Body::new(args.text.as_str())),
    )
}

/// `answer`, by a role with the right.
pub(crate) fn answer(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &AssignmentText,
) -> Result<Served, StoreError> {
    let invalid = empty(&args.text, "an answer needs a text, in words");
    on_assignment(
        store,
        work,
        Act::Answer,
        args.assignment,
        invalid,
        |actor, a| assignment::answer(work.team(), actor, a, Body::new(args.text.as_str())),
    )
}

/// `hand_back`, by the assignee: a read-only assignment's with a text, written at once; a
/// writable one's with a commit, which is checked and fetched in the copy's queue, outside the
/// writer's thread, and then recorded by [`finish_hand_back`] (design, "Handback and
/// candidates").
pub(crate) fn hand_back(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &HandBackArgs,
) -> Result<Served, StoreError> {
    let actor = work.actor();
    if let Err(refusal) = assignment::may_act(work.team(), &actor, Act::HandBack) {
        return work.refuse(store, &refusal);
    }
    let team = work.membership.team;
    let Some(a) = store.assignment(team, AssignmentId::new(args.assignment))? else {
        return work.refuse(store, &WorkRefusal::UnknownAssignment(args.assignment));
    };
    if let Work::Writable(_) = a.work {
        return hand_back_commit(store, work, &actor, &a, args);
    }
    let text = args.text.clone().unwrap_or_else(|| MailText::new(""));
    let invalid = if args.commit.is_some() {
        Some("a read-only assignment is handed back with a text, not a commit")
    } else {
        empty(
            &text,
            "a read-only assignment is handed back with a text: what it asked for, in words",
        )
    };
    on_assignment(
        store,
        work,
        Act::HandBack,
        args.assignment,
        invalid,
        |actor, a| {
            let handback = Handback::Text(Body::new(text.as_str()));
            assignment::hand_back(work.team(), actor, a, None, handback)
        },
    )
}

/// A writable handback whose copy is checked next, in that copy's queue, and whose commit is
/// then fetched into the team's repository; [`finish_hand_back`] records it.
#[derive(Debug)]
pub(crate) struct Handing {
    /// The call's id.
    pub(crate) id: u64,
    team: TeamId,
    /// The assignee, whose copy is checked.
    pub(crate) caller: ParticipantId,
    actor: Actor,
    method: &'static str,
    score: Score,
    assignment: AssignmentId,
    pub(crate) repository: Repository,
    /// The branch the copy must be on.
    pub(crate) branch: String,
    /// The recorded base.
    pub(crate) base: descant_repo::CommitId,
    /// The assignment's latest candidate's commit, if it has one.
    pub(crate) previous: Option<descant_repo::CommitId>,
    /// The commit the call named, if it named one.
    pub(crate) named: Option<String>,
    /// The ref the candidate is fetched into, but for its commit id.
    pub(crate) refs: String,
}

impl Handing {
    /// The team of the assignment.
    pub(crate) fn team(&self) -> TeamId {
        self.team
    }
}

/// What the copy's checks and the fetch found: the candidate's commit, its ref in the team's
/// repository, and the paths Git says it changed from the base.
#[derive(Debug)]
pub(crate) struct Fetched {
    pub(crate) commit: descant_repo::CommitId,
    pub(crate) reference: String,
    pub(crate) paths: Vec<String>,
}

/// Why a writable handback's copy step gave no candidate.
#[derive(Debug)]
pub(crate) enum NotFetched {
    /// A refusal of the call, with its code.
    Refused(WorkRefusal),
    /// Git failed otherwise, in words.
    Fault(String),
}

/// Step one of a writable handback, on the writer's thread: everything the store decides
/// before the copy is looked at.
fn hand_back_commit(
    store: &mut Store,
    work: &WorkCall<'_>,
    actor: &Actor,
    a: &Assignment,
    args: &HandBackArgs,
) -> Result<Served, StoreError> {
    let team = work.membership.team;
    let lease = store.latest_lease(a.id, actor.id)?;
    if let Err(refusal) = assignment::may_hand_back(work.team(), actor, a, lease.as_ref()) {
        return work.refuse(store, &refusal);
    }
    if args.text.is_some() {
        return Ok(work.invalid(
            "a writable assignment is handed back with its commit, not a text: say what you did \
             in the commit's message",
        ));
    }
    // A revision is one line of text: a control character names nothing and is not given to
    // Git.
    if let Some(named) = &args.commit
        && (named.is_empty() || named.chars().any(char::is_control))
    {
        return Ok(work.invalid("`commit` must name a commit, as its id"));
    }
    let Some(repository) = repository(store, team)? else {
        return work.refuse(store, &WorkRefusal::NotARepository);
    };
    let Some(base) = descant_repo::CommitId::parse(a.base.as_str()) else {
        return Ok(Served::Answer(internal(
            work.id,
            "the assignment's base is not a commit id Git takes",
        )));
    };
    Ok(Served::HandBack(Handing {
        id: work.id,
        team,
        caller: actor.id,
        actor: actor.clone(),
        method: work.call.method(),
        score: work.score.clone(),
        assignment: a.id,
        repository,
        branch: assignment::branch(&team.get().to_string(), a.id),
        base,
        previous: a
            .latest
            .as_ref()
            .and_then(|(_, commit)| descant_repo::CommitId::parse(commit.as_str())),
        named: args.commit.clone(),
        refs: format!("refs/descant/{}/{}", team.get(), a.id.get()),
    }))
}

/// The last step of a writable handback, once its copy was checked and its commit fetched, or
/// not: the candidate is recorded with its paths, the handback event and its notices, in one
/// transaction that checks the assignment is still dispatched with the caller's lease live.
pub(crate) fn finish_hand_back(
    store: &mut Store,
    h: &Handing,
    fetched: Result<Fetched, NotFetched>,
) -> Result<Served, StoreError> {
    let refuse = |store: &mut Store, refusal: &WorkRefusal| {
        refuse_as(store, h.id, h.team, h.caller, h.method, refusal)
    };
    let fetched = match fetched {
        Ok(fetched) => fetched,
        Err(NotFetched::Refused(refusal)) => return refuse(store, &refusal),
        Err(NotFetched::Fault(why)) => {
            return Ok(Served::Answer(internal(
                h.id,
                &format!("Git, handing back from the copy: {why}"),
            )));
        }
    };
    let Some(a) = store.assignment(h.team, h.assignment)? else {
        return refuse(store, &WorkRefusal::UnknownAssignment(h.assignment.get()));
    };
    let Work::Writable(scope) = &a.work else {
        unreachable!("an assignment's kind never changes");
    };
    let others: Vec<Scope> = store
        .holding_leases(h.team)?
        .into_iter()
        .filter(|l| l.assignment != a.id)
        .map(|l| l.scope)
        .collect();
    let others: Vec<&Scope> = others.iter().collect();
    let open = store.open_candidate_paths(h.team, a.id)?;
    let paths = assignment::changed_paths(&fetched.paths, scope, &others, &open);
    let Some(commit) = CommitId::new(fetched.commit.as_str()) else {
        return Ok(Served::Answer(internal(
            h.id,
            "Git gave a commit id Descant does not read",
        )));
    };
    let members = store.members(h.team)?;
    let team = assignment::Team {
        score: &h.score,
        members: &members,
    };
    let lease = store.latest_lease(a.id, h.caller)?;
    let handback = Handback::Candidate { commit, paths };
    let transition = match assignment::hand_back(team, &h.actor, &a, lease.as_ref(), handback) {
        Ok(transition) => transition,
        Err(refusal) => return refuse(store, &refusal),
    };
    let candidate = match &transition.event {
        Event::HandedBack { candidate, .. } => *candidate,
        _ => None,
    };
    let written = store.write_transition(&Write {
        team: h.team,
        assignment: a.id,
        actor: Some(h.caller),
        sender: None,
        read: a.state,
        transition: &transition,
        lease: lease.as_ref().map(|l| l.id),
        reference: Some(&fetched.reference),
        run_end: None,
    });
    let event = match written {
        Ok(event) => event,
        // The assignment or the lease moved since they were read: refused for the state now.
        Err(StoreError::Stale(_)) => {
            let state = store
                .assignment(h.team, a.id)?
                .map_or(State::Abandoned, |a| a.state);
            let refusal = WorkRefusal::WrongState {
                act: Act::HandBack,
                state,
            };
            return refuse(store, &refusal);
        }
        Err(e) => return Err(e),
    };
    // A kill here leaves the candidate, its handback event and its notices, written together.
    crash_point("hand_back");
    transitioned(store, h.id, a.id, &transition, event, candidate)
}

/// `verify`, by a role with the right: queues a run of the handed-back assignment's latest
/// candidate, recorded as an event of the assignment with the run (design, "Verification").
/// The queue takes it up once the call is answered.
pub(crate) fn verify(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &VerifyArgs,
) -> Result<Served, StoreError> {
    let actor = work.actor();
    if let Err(refusal) = assignment::may_act(work.team(), &actor, Act::Verify) {
        return work.refuse(store, &refusal);
    }
    let team = work.membership.team;
    let Some(a) = store.assignment(team, AssignmentId::new(args.assignment))? else {
        return work.refuse(store, &WorkRefusal::UnknownAssignment(args.assignment));
    };
    let run = store.next_run_id()?;
    let transition = match assignment::verify(work.team(), &actor, &a, run) {
        Ok(transition) => transition,
        Err(refusal) => return work.refuse(store, &refusal),
    };
    let event = store.write_transition(&Write {
        team,
        assignment: a.id,
        actor: Some(actor.id),
        sender: None,
        read: a.state,
        transition: &transition,
        lease: None,
        reference: None,
        run_end: None,
    })?;
    // A kill here leaves the run queued with its event: the next start takes it up.
    crash_point("verify");
    let Event::VerificationQueued { commit, .. } = &transition.event else {
        unreachable!("`assignment::verify` queues a run");
    };
    let response = Response::result(
        work.id,
        &VerificationQueued {
            assignment: a.id.get(),
            run: run.get(),
            commit: commit.as_str().to_owned(),
            event: event.get(),
        },
    );
    Ok(Served::Verify { response, team })
}

/// A run as the control channel shows it: its result with its commit.
pub(crate) fn run_status(entry: RunEntry) -> VerificationRun {
    VerificationRun {
        run: entry.run.id.get(),
        assignment: entry.run.assignment.get(),
        commit: entry.run.commit.as_str().to_owned(),
        state: entry.run.state,
        exit_code: entry.exit_code,
        keep_ignored: entry.keep_ignored,
        detail: entry.detail,
        log: entry.log,
    }
}

/// `decide` on a handed-back assignment, by a role with the right. Accepting a writable one
/// names its latest candidate, and is judged on that candidate's contested paths and on
/// whether a run of its commit passed; it writes the store only (design, "Acceptance").
pub(crate) fn decide(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &DecideArgs,
) -> Result<Served, StoreError> {
    let reason = args.reason.as_ref().and_then(|r| Reason::new(r.as_str()));
    let invalid = match (args.decision, &reason) {
        (DecisionKind::Accept, None) if args.override_ => {
            Some("an override is given with its reason, in words")
        }
        (DecisionKind::SendBack | DecisionKind::Abandon, _) if args.override_ => {
            Some("only an acceptance takes an override")
        }
        (DecisionKind::SendBack | DecisionKind::Abandon, None) => {
            Some("to send back or abandon, give a reason, in words")
        }
        (DecisionKind::Accept, _) | (DecisionKind::SendBack | DecisionKind::Abandon, Some(_)) => {
            None
        }
    };
    let invalid = invalid.or_else(|| {
        (args.candidate.is_some() && args.decision != DecisionKind::Accept)
            .then_some("only an acceptance names a candidate")
    });
    // The facts of the candidate named, when it is the latest: the domain refuses any other.
    let team = work.membership.team;
    let facts = match store.assignment(team, AssignmentId::new(args.assignment))? {
        Some(a) => match (&a.latest, args.candidate) {
            (Some((n, commit)), Some(named)) if *n == named => AcceptFacts {
                contested: store.contested_paths(a.id, *n)?,
                passed: store.passed(a.id, commit)?,
            },
            _ => AcceptFacts::default(),
        },
        None => AcceptFacts::default(),
    };
    on_assignment(
        store,
        work,
        Act::Decide,
        args.assignment,
        invalid,
        |actor, a| {
            let reason = reason.clone();
            let decision = match args.decision {
                // A reason given with an acceptance and no override is not recorded: nothing
                // is overridden.
                DecisionKind::Accept => Decision::Accept {
                    candidate: args.candidate,
                    override_reason: reason.filter(|_| args.override_),
                },
                DecisionKind::SendBack => {
                    Decision::SendBack(reason.expect("a send back without its reason is invalid"))
                }
                DecisionKind::Abandon => {
                    Decision::Abandon(reason.expect("an abandonment without its reason is invalid"))
                }
            };
            assignment::decide(work.team(), actor, a, decision, &facts)
        },
    )
}

/// `abandon` of a created or dispatched assignment, by its creator or a role with `decide`.
pub(crate) fn abandon(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &AbandonArgs,
) -> Result<Served, StoreError> {
    let reason = Reason::new(args.reason.as_str());
    let invalid = reason
        .is_none()
        .then_some("an assignment is abandoned with a reason, in words");
    on_assignment(
        store,
        work,
        Act::Abandon,
        args.assignment,
        invalid,
        |actor, a| {
            let reason = reason.expect("an abandonment without its reason is invalid");
            assignment::abandon(work.team(), actor, a, reason)
        },
    )
}

/// `reclaim` of a dispatched assignment whose assignee is a stopped worker, by a role with
/// `dispatch` (FEAT-004 design, "Reclaim and the old holder"). Decided from the store alone, on
/// the writer's thread: the assignee must be a worker with no process and no credential
/// recorded, and `start` records a credential before it spawns a process, so a worker being
/// started is not taken for a stopped one. The lease is superseded and the assignment returns
/// to created, in one transaction with its notices; the old holder's copy stays as it was.
pub(crate) fn reclaim(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &ReclaimArgs,
) -> Result<Served, StoreError> {
    let actor = work.actor();
    if let Err(refusal) = assignment::may_act(work.team(), &actor, Act::Reclaim) {
        return work.refuse(store, &refusal);
    }
    let team = work.membership.team;
    let Some(a) = store.assignment(team, AssignmentId::new(args.assignment))? else {
        return work.refuse(store, &WorkRefusal::UnknownAssignment(args.assignment));
    };
    // A created or final assignment is refused for its state by `domain`, whatever its holder.
    let holder = match a.assignee {
        Some(assignee) => store.holder(assignee)?,
        None => assignment::Holder::StoppedWorker,
    };
    let lease = store
        .holding_leases(team)?
        .into_iter()
        .find(|l| l.assignment == a.id)
        .map(|l| l.id);
    let transition = match assignment::reclaim(work.team(), &actor, &a, holder, lease) {
        Ok(transition) => transition,
        Err(refusal) => return work.refuse(store, &refusal),
    };
    let event = store.write_transition(&Write {
        team,
        assignment: a.id,
        actor: Some(actor.id),
        sender: None,
        read: a.state,
        transition: &transition,
        lease: None,
        reference: None,
        run_end: None,
    })?;
    // A kill here leaves the reclaim, its superseded lease and its notices, written together.
    crash_point("reclaim");
    transitioned(store, work.id, a.id, &transition, event, None)
}

/// `assignments`: the team's list, or one with its history.
pub(crate) fn list(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &AssignmentsArgs,
) -> Result<Served, StoreError> {
    let actor = work.actor();
    if let Err(refusal) = assignment::list(work.team(), &actor) {
        return work.refuse(store, &refusal);
    }
    let team = work.membership.team;
    let assignments = match args.assignment {
        Some(n) => {
            let Some(entry) = store.assignment_entry(team, AssignmentId::new(n))? else {
                return work.refuse(store, &WorkRefusal::UnknownAssignment(n));
            };
            let history = store
                .events(entry.assignment.id, HISTORY_PAGE)?
                .into_iter()
                .map(|e| AssignmentEvent {
                    event: e.id.get(),
                    kind: e.kind,
                    actor: e.actor.map(ParticipantId::get),
                    at: e.at,
                    details: MailText::new(e.details.as_str()),
                })
                .collect();
            let runs = store
                .runs_of(entry.assignment.id)?
                .into_iter()
                .map(run_status)
                .collect();
            let mut status = status_of(entry, history);
            status.verifications = runs;
            vec![status]
        }
        None => store
            .assignments(team, !args.all, ASSIGNMENT_PAGE)?
            .into_iter()
            .map(|entry| status_of(entry, Vec::new()))
            .collect(),
    };
    Ok(Served::Answer(Response::result(
        work.id,
        &Assignments { assignments },
    )))
}

fn status_of(entry: AssignmentEntry, history: Vec<AssignmentEvent>) -> AssignmentStatus {
    let a = entry.assignment;
    let (writable, scope) = match &a.work {
        Work::ReadOnly => (false, Vec::new()),
        Work::Writable(scope) => (true, scope.paths().map(ToString::to_string).collect()),
    };
    AssignmentStatus {
        assignment: a.id.get(),
        state: a.state.into(),
        outcome: MailText::new(entry.outcome.as_str()),
        base: a.base.as_str().to_owned(),
        writable,
        scope,
        creator: a.creator.get(),
        assignee: a.assignee.map(ParticipantId::get),
        dispatcher: a.dispatcher.map(ParticipantId::get),
        created_at: entry.created_at,
        history,
        verifications: Vec::new(),
    }
}

/// The repository a team with work rules is founded in, from the founder's `directory`: its
/// top directory and common Git directory, as text; `Err` with the refusal or fault to answer.
pub(crate) fn found_in(id: u64, directory: &str) -> Result<(String, String), Response> {
    let git = Git::default();
    if let Err(e) = git.check_version() {
        return Err(Response::fault(
            Some(id),
            rpc_error::INVALID_PARAMS,
            format!("this score has work rules, which need Git: {e}"),
        ));
    }
    let repository = match git.repository_of(Path::new(directory)) {
        Ok(repository) => repository,
        Err(descant_repo::Error::NotARepository { .. }) => {
            let refusal = WorkRefusal::NotARepository;
            return Err(Response::refused(
                Some(id),
                (&refusal).into(),
                refusal.to_string(),
            ));
        }
        Err(e) => {
            return Err(Response::fault(
                Some(id),
                rpc_error::INVALID_PARAMS,
                format!("finding the repository of {directory}: {e}"),
            ));
        }
    };
    // A SHA-256 repository cannot be a team's in this phase: refused here, naming its format,
    // rather than failing later at a writer's copy (design, "Security").
    match git.object_format(&repository) {
        Ok(format) if format == "sha1" => {}
        Ok(format) => {
            let refusal = WorkRefusal::NotARepository;
            return Err(Response::refused(
                Some(id),
                (&refusal).into(),
                format!(
                    "{refusal}: the repository's object format is {format}, and only sha1 \
                     repositories can hold a team's work in this phase"
                ),
            ));
        }
        Err(e) => {
            return Err(Response::fault(
                Some(id),
                rpc_error::INVALID_PARAMS,
                format!("reading the object format of the repository of {directory}: {e}"),
            ));
        }
    }
    let text = |path: &Path| path.to_str().map(str::to_owned);
    match (text(repository.toplevel()), text(repository.git_dir())) {
        (Some(top), Some(git_dir)) => Ok((top, git_dir)),
        _ => Err(Response::fault(
            Some(id),
            rpc_error::INVALID_PARAMS,
            "the repository's path is not UTF-8, which Descant does not record",
        )),
    }
}
