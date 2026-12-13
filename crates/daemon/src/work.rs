//! The work calls (FEAT-004 design, "The assignment lifecycle", "Tools and commands"):
//! `create_assignment`, `dispatch`, `ask`, `answer`, `hand_back`, `decide`, `abandon` and
//! `assignments`, on the writer's thread.
//!
//! Each is decided in `domain::assignment` against the team's score and members (INV-003), and
//! each transition is written with its notices in one store transaction; a refusal is appended
//! to the team's record before the reply, as any refusal within a team is. Git is reached only
//! through `repo`, in the team's repository the team was founded in.

use std::path::Path;

use descant_domain::assignment::{
    self, AcceptFacts, Act, Actor, Assignment, CommitId, Decision, Handback, Reason, Scope, State,
    Transition, Work, WorkRefusal,
};
use descant_domain::authorize::{Member, Membership};
use descant_domain::ids::{AssignmentId, ParticipantId, TeamId};
use descant_domain::mail::Body;
use descant_domain::score::{Right, Score};
use descant_protocol::{
    AbandonArgs, AssignmentCreated, AssignmentEvent, AssignmentStatus, AssignmentText, Assignments,
    AssignmentsArgs, Call, CreateAssignmentArgs, DecideArgs, DecisionKind, DispatchArgs,
    Dispatched, MailText, NoticeSent, Response, Transitioned, rpc_error,
};
use descant_repo::{Git, Repository};
use descant_store::{
    ASSIGNMENT_PAGE, AssignmentEntry, NewAssignment, RecordKind, Store, StoreError, Write,
};

use crate::calls::{Served, internal};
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
        let code = descant_protocol::Refusal::from(refusal);
        // The refusal's words name acts, states, ids and paths, never a text of the caller's.
        let detail = format!("{}: {}: {refusal}", code.code(), self.call.method());
        store.append_record(
            self.membership.team,
            Some(self.membership.participant),
            RecordKind::Refusal,
            &detail,
        )?;
        Ok(Served::Answer(Response::refused(
            Some(self.id),
            code,
            refusal.to_string(),
        )))
    }
}

/// The ref that keeps assignment `a`'s base reachable in the team's repository.
fn base_ref(team: TeamId, a: AssignmentId) -> String {
    format!("refs/descant/{}/{}/base", team.get(), a.get())
}

/// The team's repository, as it was recorded when the team was founded.
fn repository(store: &Store, team: TeamId) -> Result<Option<Repository>, StoreError> {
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
    if let Work::Writable(_) = a.work {
        // A writable dispatch takes a lease and prepares a copy (FEAT-004/WP-008).
        let refusal = WorkRefusal::WorkNotAllowed {
            act: Act::Dispatch,
            why: "a writable assignment is not dispatched in this version of Descant: a \
                  writable dispatch, with a copy and a lease, is not available yet; dispatch a \
                  read-only one"
                .into(),
        };
        return work.refuse(store, &refusal);
    }
    // A dispatched assignment's base must stay reachable (RISK-003): without its ref, no
    // dispatch.
    if let Some(repository) = repository(store, team)?
        && let Err(e) = keep_base(&repository, team, a.id, &a.base)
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
    let notice = store.notice_of(event, to)?;
    let response = Response::result(
        work.id,
        &Dispatched {
            assignment: a.id.get(),
            to: to.get(),
            notice: notice.map(descant_domain::ids::MailId::get),
        },
    );
    Ok(match notice {
        Some(_) => Served::Deliver(response, vec![to]),
        None => Served::Answer(response),
    })
}

/// Why a writable assignment's act is refused in this version: its handback of a commit, and the
/// decisions on one, come with FEAT-004/WP-009.
fn writable_not_yet(act: Act) -> WorkRefusal {
    WorkRefusal::WorkNotAllowed {
        act,
        why: "the assignment is writable, and a writable assignment's handback of a commit, and \
              a decision on it, are not available in this version of Descant yet"
            .into(),
    }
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
        work.id,
        &Transitioned {
            assignment: a.id.get(),
            state: transition.next.into(),
            event: event.get(),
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

/// `hand_back` of a read-only assignment with a text, by its assignee. A writable one's, with a
/// commit, comes with FEAT-004/WP-009.
pub(crate) fn hand_back(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &AssignmentText,
) -> Result<Served, StoreError> {
    let invalid = empty(
        &args.text,
        "a read-only assignment is handed back with a text: what it asked for, in words",
    );
    on_assignment(
        store,
        work,
        Act::HandBack,
        args.assignment,
        invalid,
        |actor, a| {
            let handback = Handback::Text(Body::new(args.text.as_str()));
            match assignment::hand_back(work.team(), actor, a, None, handback) {
                // Its own assignee, in the state to hand back: refused for its kind alone.
                Err(WorkRefusal::WorkNotAllowed { .. })
                    if matches!(a.work, Work::Writable(_))
                        && a.assignee == Some(actor.id)
                        && a.state == State::Dispatched =>
                {
                    Err(writable_not_yet(Act::HandBack))
                }
                decided => decided,
            }
        },
    )
}

/// `decide` on a handed-back read-only assignment, by a role with the right.
pub(crate) fn decide(
    store: &mut Store,
    work: &WorkCall<'_>,
    args: &DecideArgs,
) -> Result<Served, StoreError> {
    let reason = args.reason.as_ref().and_then(|r| Reason::new(r.as_str()));
    let decision = match (args.decision, reason) {
        // A reason given with an acceptance is not recorded: an acceptance of read-only work
        // needs no override.
        (DecisionKind::Accept, _) => Some(Decision::Accept {
            candidate: None,
            override_reason: None,
        }),
        (DecisionKind::SendBack, Some(reason)) => Some(Decision::SendBack(reason)),
        (DecisionKind::Abandon, Some(reason)) => Some(Decision::Abandon(reason)),
        (DecisionKind::SendBack | DecisionKind::Abandon, None) => None,
    };
    let invalid = decision
        .is_none()
        .then_some("to send back or abandon, give a reason, in words");
    on_assignment(
        store,
        work,
        Act::Decide,
        args.assignment,
        invalid,
        |actor, a| {
            if let Work::Writable(_) = a.work {
                return Err(writable_not_yet(Act::Decide));
            }
            let decision = decision.expect("a decision without its reason is invalid");
            assignment::decide(work.team(), actor, a, decision, &AcceptFacts::default())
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
            vec![status_of(entry, history)]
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
