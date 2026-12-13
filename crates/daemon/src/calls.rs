//! Serving a call once `hello` is said, on the writer's thread (FEAT-002 design,
//! "Enforcement"). Each call is resolved to its caller from the credential, mapped to the
//! `domain` action it asks for, decided there, and only then served. A call refused within a team
//! has the refusal appended to the team's record before the reply is sent, so the reply never
//! tells of a refusal the record does not hold.

use std::collections::{BTreeMap, HashMap};

use descant_agents::Agent;

use descant_domain::assignment::{Act, WorkRefusal};
use descant_domain::authorize::{
    self, Action, Allowed, Membership, Principal, Refusal, SessionAction, TeamAction,
};
use descant_domain::ids::{ClientId, MailId, ParticipantId, SessionId, TeamId};
use descant_domain::mail::{Body, Label};
use descant_domain::score::{Isolation, Permissions, Right, RoleName};
use descant_domain::team;
use descant_domain::waiting::{AssignmentFacts, Attending, LeaseFacts};
use descant_protocol::tools::Tool;
use descant_protocol::{
    Call, Caller, Credential, DaemonStatus, Faulted, FoundArgs, FoundResult, Health, Inbox,
    InboxMail, MailPage, PROTOCOL_VERSION, Problem, Reachable, Response, RetryResult, RoleEntry,
    SendArgs, SendResult, SessionState, StartArgs, Stopping, TeamDescription, TeamHealth,
    TeamSummary, View, ViewArgs, Waited, rpc_error,
};
use descant_store::{Chosen, NewMail, NewTeam, RecordKind, Sent, Store, StoreError, TeamView};

use crate::sessions::{self, Attended};
use crate::workers::StartPlan;
use crate::{config, crash_point};
use crate::{credential, status, waking, work};

/// What serving a call decided, on the writer's thread. Starting and stopping a worker go
/// on outside it, in `workers`, and are answered from there.
#[derive(Debug)]
pub(crate) enum Served {
    /// The answer.
    Answer(Response),
    /// The answer, and these participants may have mail to be offered.
    Deliver(Response, Vec<ParticipantId>),
    /// Start this worker, then answer with its id.
    Start { id: u64, plan: StartPlan },
    /// Stop this worker, then answer.
    Stop { id: u64, worker: ParticipantId },
    /// Prepare the copy of a writable dispatch whose lease is taken, then finish it.
    Prepare(work::Preparing),
    /// Check the copy of a writable handback and fetch its commit, then record it.
    HandBack(work::Handing),
    /// A verification run was queued in `team`: answer, and have the team's queue take it up.
    Verify { response: Response, team: TeamId },
    /// `health` of the daemon and its teams: answer it once the agents are added, and Git when
    /// the flag says an open team has work rules.
    Health(u64, Health, bool),
    /// `status` of the teams: answer it once the running workers are added.
    Status(u64, Vec<TeamFacts>),
    /// `view` of the teams: answer it, with their latest mail, once the running workers are
    /// added.
    View {
        id: u64,
        teams: Vec<TeamFacts>,
        mail: Vec<MailPage>,
    },
    /// `session.wait`: answer once `answer` is given, or forget waiter `waiter` of `session`
    /// when its call closes first.
    Wait {
        id: u64,
        session: SessionId,
        waiter: u64,
        answer: waking::Answer,
    },
    /// A dispatch whose team was closed while its copy was prepared: remove the team's copies,
    /// then answer with `response`, its `team_closed` refusal.
    DispatchClosed { response: Response, team: TeamId },
    /// A team was closed, with its work: stop these workers and its running verification run,
    /// remove its copies, then answer.
    Close {
        id: u64,
        team: TeamId,
        workers: Vec<ParticipantId>,
        unacknowledged: u64,
    },
}

/// What the store holds of a team for `status`: its view when it is open.
#[derive(Debug)]
pub(crate) struct TeamFacts {
    pub(crate) name: String,
    pub(crate) score: String,
    pub(crate) view: Option<TeamView>,
    /// The session attending the team, as waking sees it.
    pub(crate) session: Option<Attending>,
    /// For an open team with work rules, what the waiting view needs of its work.
    pub(crate) work: Option<WorkFacts>,
}

/// What the waiting view needs of a team's work (FEAT-004 design, "The waiting view"): its
/// open assignments and holding leases, and the roles of its score with each work right, who
/// must act where a right does.
#[derive(Debug)]
pub(crate) struct WorkFacts {
    pub(crate) assignments: Vec<AssignmentFacts>,
    pub(crate) leases: Vec<LeaseFacts>,
    pub(crate) roles: BTreeMap<Right, Vec<String>>,
    /// Its open assignments as `status` and `view` show them.
    pub(crate) open: Vec<descant_store::OpenWork>,
}

/// What a call after `hello` decided. `attended` is what the daemon keeps of attended
/// sessions beside the store.
pub(crate) fn serve(
    store: &mut Store,
    human: &[u8; 32],
    attended: &Attended,
    id: u64,
    call: &Call,
) -> Served {
    let served = match decide(store, human, attended, id, call) {
        Ok(served) => served,
        Err(e) => Served::Answer(internal(id, &format!("the state database: {e}"))),
    };
    // Whatever the call changed (a mail for the Human, a turn's end, a new waiter), a session
    // it made due is woken in the same step.
    if let Err(e) = waking::wake_due(store, attended) {
        eprintln!("descant daemon: waking attended sessions: {e}");
    }
    served
}

fn decide(
    store: &mut Store,
    human: &[u8; 32],
    attended: &Attended,
    id: u64,
    call: &Call,
) -> Result<Served, StoreError> {
    // A hook that cannot read its input cannot name its session: only the key is checked.
    if let (Call::SessionFault(fault), Caller::Session(caller)) = (call, call.caller()) {
        if !sessions::key_matches(&attended.key, &caller.key) {
            return Ok(Served::Answer(refused(id, &Refusal::NotRegistered)));
        }
        attended.fault(caller.agent, &fault.args);
        return Ok(Served::Answer(Response::result(id, &Faulted {})));
    }
    let principal = match call.caller() {
        Caller::Nobody => None,
        Caller::Credential(presented) => principal(store, human, presented)?,
        Caller::Session(caller) => {
            let principal = sessions::principal(store, &attended.key, caller)?;
            if let (Some(Principal::Session { session, .. }), Some(program)) =
                (&principal, &caller.codex_program)
            {
                attended.wakes.program(*session, program);
            }
            principal
        }
    };
    let Some(principal) = principal else {
        return Ok(Served::Answer(refused(id, &Refusal::NotRegistered)));
    };
    match call.action() {
        Action::Open => Ok(Served::Answer(Response::fault(
            Some(id),
            rpc_error::INVALID_REQUEST,
            "hello was already said on this connection",
        ))),
        Action::Session(action) => {
            let session = SessionCall {
                human,
                attended,
                principal: &principal,
            };
            session_call(store, id, &session, action, call)
        }
        Action::Daemon(action) => match authorize::authorize_daemon(&principal, action) {
            Err(refusal) => Ok(Served::Answer(refused(id, &refusal))),
            Ok(()) if matches!(call, Call::Health(_)) => {
                health(store, attended).map(|(health, work)| Served::Health(id, health, work))
            }
            Ok(()) if matches!(call, Call::Status(_)) => {
                status(store, attended).map(|teams| Served::Status(id, teams))
            }
            Ok(()) if let Call::TeamClose(close) = call => close_team(store, id, &close.args.team),
            Ok(()) if let Call::View(view_call) = call => {
                view(store, attended, id, &view_call.args)
            }
            Ok(())
                if let (Call::TeamFound(found), Principal::Session { session, .. }) =
                    (call, &principal) =>
            {
                found_team(store, id, &found.args, Some(*session)).map(Served::Answer)
            }
            Ok(()) => daemon_call(store, id, call).map(Served::Answer),
        },
        Action::Team { team, action } => {
            let (mine, by_human) = match &principal {
                Principal::Human => (store.human_memberships()?, true),
                Principal::Worker(membership) => (vec![membership.clone()], false),
                Principal::Session { attends, .. } => (attends.iter().cloned().collect(), true),
            };
            let membership = match authorize::choose_team(team, &mine) {
                Ok(membership) => membership,
                Err(refusal) => {
                    if let Some(refusal) = replaced(store, &principal)? {
                        return Ok(Served::Answer(refused(id, &refusal)));
                    }
                    if let (Principal::Session { attends: None, .. }, Some(act)) =
                        (&principal, work_act(action))
                    {
                        return Ok(Served::Answer(work_unattended(id, act)));
                    }
                    return Ok(Served::Answer(refused(id, &refusal)));
                }
            };
            team_call(store, id, membership, by_human, action, call)
        }
    }
}

/// The act of a work call, `None` for any other call within a team.
fn work_act(action: TeamAction<'_>) -> Option<Act> {
    match action {
        TeamAction::CreateAssignment => Some(Act::Create),
        TeamAction::Dispatch { .. } => Some(Act::Dispatch),
        TeamAction::Assignments => Some(Act::List),
        TeamAction::OnAssignment(act) => Some(act),
        TeamAction::Send { .. }
        | TeamAction::Start { .. }
        | TeamAction::StartAgain { .. }
        | TeamAction::Stop { .. }
        | TeamAction::Retry { .. }
        | TeamAction::Describe => None,
    }
}

/// A work call in a conversation-only team: `work_not_allowed`, before its recipient or
/// assignment is looked at (AC-001; CHG-002: a Codex session lists the work tools there),
/// written to the team's record.
fn work_in_conversation(
    store: &mut Store,
    id: u64,
    membership: &Membership,
    call: &Call,
    act: Act,
) -> Result<Served, StoreError> {
    let refusal = WorkRefusal::WorkNotAllowed {
        act,
        why: "the team's score has no work rules".into(),
    };
    work::refuse_as(
        store,
        id,
        membership.team,
        membership.participant,
        call.method(),
        &refusal,
    )
}

/// A work call of a session that attends no team: `work_not_allowed`, as in a conversation-only
/// team, since a Codex session lists the work tools before it attends any (CHG-002). No team
/// has a record to name it in.
fn work_unattended(id: u64, act: Act) -> Response {
    let refusal = WorkRefusal::WorkNotAllowed {
        act,
        why: "this session attends no team; `found` or `attend` a team with work rules first"
            .into(),
    };
    Response::refused(
        Some(id),
        descant_protocol::Refusal::from(&refusal),
        refusal.to_string(),
    )
}

/// [`Refusal::Replaced`] for a session that attends nothing since a newer one took its place.
fn replaced(store: &Store, principal: &Principal) -> Result<Option<Refusal>, StoreError> {
    let Principal::Session {
        session,
        attends: None,
    } = principal
    else {
        return Ok(None);
    };
    Ok(store
        .session(*session)?
        .and_then(|s| s.replaced_in)
        .map(Refusal::Replaced))
}

/// Who calls a session method, and what the daemon keeps for it.
struct SessionCall<'a> {
    human: &'a [u8; 32],
    attended: &'a Attended,
    principal: &'a Principal,
}

/// A method only an attended session calls.
fn session_call(
    store: &mut Store,
    id: u64,
    caller: &SessionCall<'_>,
    action: SessionAction<'_>,
    call: &Call,
) -> Result<Served, StoreError> {
    let session = match authorize::authorize_session(caller.principal) {
        Ok(session) => session,
        Err(refusal) => return Ok(Served::Answer(refused(id, &refusal))),
    };
    match (action, call) {
        (SessionAction::TurnStart, Call::SessionTurnStart(start)) => {
            let mut started =
                sessions::turn_start(store, caller.human, caller.attended, session, &start.args)?;
            started.card = attended_card(store, session)?;
            started.work = attends_work(store, session)?;
            return Ok(Served::Answer(Response::result(id, &started)));
        }
        (SessionAction::TurnEnd, Call::SessionTurnEnd(end)) => {
            let ended =
                sessions::turn_end(store, caller.human, caller.attended, session, &end.args)?;
            return Ok(Served::Answer(Response::result(id, &ended)));
        }
        (SessionAction::Wait, Call::SessionWait(wait)) => {
            if wait.args.idle {
                caller.attended.reported_idle(session);
            }
            let turn = wait.args.agent_turn.as_deref();
            let Some((waiter, answer)) = caller.attended.wakes.wait(session, turn) else {
                // A later turn has started since the one whose end started this waiter.
                return Ok(Served::Answer(Response::result(id, &Waited { wake: None })));
            };
            return Ok(Served::Wait {
                id,
                session,
                waiter,
                answer,
            });
        }
        (SessionAction::TurnStart | SessionAction::TurnEnd | SessionAction::Wait, _) => {
            unreachable!("`Call::action` maps each turn method to its own action")
        }
        (SessionAction::Fault, _) => unreachable!("`session.fault` is served by `decide`"),
        (SessionAction::Register, _) => {}
        (SessionAction::End, _) => sessions::ended(store, caller.attended, session, "it ended")?,
        (SessionAction::Attend { team }, _) => {
            let mine = store.human_memberships()?;
            let membership = match authorize::choose_team(Some(team), &mine) {
                Ok(membership) => membership,
                Err(refusal) => return Ok(Served::Answer(refused(id, &refusal))),
            };
            sessions::attend(store, session, Some(membership.participant))?;
        }
    }
    Ok(Served::Answer(Response::result(
        id,
        &session_state(store, session)?,
    )))
}

/// What a session's call answers: the session and the team it attends.
fn session_state(store: &Store, session: SessionId) -> Result<SessionState, StoreError> {
    Ok(SessionState {
        session: session.get(),
        card: attended_card(store, session)?,
        work: attends_work(store, session)?,
        attends: store.attended_membership(session)?.map(|m| m.name),
        open_teams: store
            .human_memberships()?
            .into_iter()
            .filter(|m| !m.closed)
            .map(|m| m.name)
            .collect(),
    })
}

/// Whether the team `session` attends is open and its score has work rules: the work tools are
/// then the session's to list (FEAT-004 design, decision 5).
fn attends_work(store: &Store, session: SessionId) -> Result<bool, StoreError> {
    let Some(membership) = store.attended_membership(session)? else {
        return Ok(false);
    };
    if membership.closed {
        return Ok(false);
    }
    Ok(team_rules(store, membership.team)?.is_ok_and(|checked| checked.score.has_work_rules()))
}

/// The Human's role card in the team `session` attends; `None` when it attends none, or the
/// team's score no longer checks.
fn attended_card(store: &Store, session: SessionId) -> Result<Option<String>, StoreError> {
    let Some(membership) = store.attended_membership(session)? else {
        return Ok(None);
    };
    let Ok(checked) = team_rules(store, membership.team)? else {
        return Ok(None);
    };
    let Some(me) = store
        .members(membership.team)?
        .into_iter()
        .find(|m| m.id == membership.participant)
    else {
        return Ok(None);
    };
    Ok(Some(card_of(
        store,
        &checked,
        &membership,
        me.id,
        &me.role,
    )?))
}

/// Who a credential belongs to; `None` when it is no one's.
fn principal(
    store: &Store,
    human: &[u8; 32],
    presented: &Credential,
) -> Result<Option<Principal>, StoreError> {
    if credential::matches(presented, human) {
        return Ok(Some(Principal::Human));
    }
    Ok(store
        .worker_by_credential(&credential::hash(presented))?
        .map(Principal::Worker))
}

/// A method of the daemon itself, once the caller is known to be the Human.
fn daemon_call(store: &mut Store, id: u64, call: &Call) -> Result<Response, StoreError> {
    match call {
        Call::DaemonStatus(_) => {
            let teams = store.teams()?;
            Ok(Response::result(
                id,
                &DaemonStatus {
                    pid: std::process::id(),
                    daemon: DAEMON_VERSION.to_owned(),
                    protocol: PROTOCOL_VERSION,
                    teams: teams
                        .into_iter()
                        .map(|t| TeamSummary {
                            name: t.name,
                            score: t.score,
                            closed: t.closed,
                        })
                        .collect(),
                },
            ))
        }
        Call::DaemonStop(_) => Ok(Response::result(id, &Stopping {})),
        Call::Inbox(_) => {
            let mails = store
                .human_mail()?
                .into_iter()
                .map(|mail| InboxMail {
                    team: mail.team,
                    mail: mail.mail.get(),
                    from: mail.from.get(),
                    from_role: mail.from_role.to_string(),
                    kind: mail.label.kind.map(Into::into),
                    reply_to: mail.label.reply_to.map(MailId::get),
                    body: descant_protocol::MailText::new(mail.body.as_str()),
                })
                .collect();
            Ok(Response::result(id, &Inbox { mails }))
        }
        Call::VerificationLog(log) => {
            let run = descant_domain::ids::RunId::new(log.args.run);
            Ok(match store.run(run)? {
                Some(entry) => Response::result(id, &work::run_status(entry)),
                None => Response::fault(
                    Some(id),
                    rpc_error::INVALID_PARAMS,
                    format!("there is no verification run {}", log.args.run),
                ),
            })
        }
        Call::Health(_) | Call::Status(_) | Call::TeamClose(_) | Call::View(_) => {
            unreachable!("served by `decide`, which hands the rest to `workers`")
        }
        Call::TeamFound(found) => found_team(store, id, &found.args, None),
        Call::SessionFault(_)
        | Call::Hello(_)
        | Call::Send(_)
        | Call::Start(_)
        | Call::Stop(_)
        | Call::Retry(_)
        | Call::TeamDescribe(_)
        | Call::SessionRegister(_)
        | Call::SessionEnd(_)
        | Call::TeamAttend(_)
        | Call::SessionTurnStart(_)
        | Call::SessionTurnEnd(_)
        | Call::SessionWait(_)
        | Call::CreateAssignment(_)
        | Call::Dispatch(_)
        | Call::Assignments(_)
        | Call::Ask(_)
        | Call::Answer(_)
        | Call::HandBack(_)
        | Call::Verify(_)
        | Call::Decide(_)
        | Call::Abandon(_)
        | Call::Reclaim(_) => {
            unreachable!("`Call::action` maps only daemon methods to `Action::Daemon`")
        }
    }
}

/// `health`: the daemon itself, each team whose score no longer checks, and each team with work
/// rules whose repository is gone; with whether an open team has work rules, so that Git is
/// checked. A team is decided by the score text it keeps, so a newer Descant that reads that
/// text differently leaves the team unable to decide anything. The agents and Git are added
/// after, off the writer's thread, since finding their versions runs them.
fn health(store: &Store, attended: &Attended) -> Result<(Health, bool), StoreError> {
    let mut teams = Vec::new();
    let mut work = false;
    for team in store.teams()?.into_iter().filter(|team| !team.closed) {
        let repository = store.team_repository(team.id)?;
        work |= repository.is_some();
        let problem = match team_rules(store, team.id)? {
            Ok(_) => {
                repository.and_then(|(top, git_dir)| repository_gone(&team.name, &top, &git_dir))
            }
            Err(TeamFault::ScoreMissing) => Some(Problem {
                what: "its score is missing from the state database".to_owned(),
                fix: format!(
                    "found a new team; this one cannot decide any call: close it with `descant \
                     team close {}`",
                    team.name
                ),
            }),
            Err(TeamFault::ScoreFails(findings)) => Some(Problem {
                what: format!(
                    "its score no longer checks: {}",
                    findings
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                fix: format!(
                    "the findings above are of the score text the team keeps, by line and \
                     column; correct them in a copy of score `{}`, check it with `descant score \
                     check <file>`, and found a new team from it. Team `{}` cannot decide any \
                     call: close it with `descant team close {}`",
                    team.score, team.name, team.name
                ),
            }),
        };
        teams.push(TeamHealth {
            name: team.name,
            score: team.score,
            problem,
        });
    }
    let health = Health {
        pid: std::process::id(),
        daemon: DAEMON_VERSION.to_owned(),
        protocol: PROTOCOL_VERSION,
        teams,
        agents: Vec::new(),
        faults: attended.faults(),
        git: None,
    };
    Ok((health, work))
}

/// The problem of team `name` when its repository, `top` with its Git directory `git_dir` as
/// recorded at its founding, is gone: its work cannot go on.
fn repository_gone(name: &str, top: &str, git_dir: &str) -> Option<Problem> {
    let gone = [top, git_dir]
        .into_iter()
        .find(|dir| !std::path::Path::new(dir).is_dir())?;
    Some(Problem {
        what: format!("its repository is gone: {gone} is not a directory"),
        fix: format!(
            "put the repository back at {top}, as it was when the team was founded; or close the \
             team with `descant team close {name}` and found a new one in a repository"
        ),
    })
}

/// What `status` reads of each team, in the order they were founded.
fn status(store: &Store, attended: &Attended) -> Result<Vec<TeamFacts>, StoreError> {
    let humans: HashMap<String, ParticipantId> = store
        .human_memberships()?
        .into_iter()
        .map(|m| (m.name, m.participant))
        .collect();
    store
        .teams()?
        .into_iter()
        .map(|team| {
            let view = if team.closed {
                None
            } else {
                Some(store.team_view(team.id)?)
            };
            let session = match humans.get(&team.name) {
                Some(&human) if view.is_some() => store.attended_by(human)?.map(|session| {
                    attended
                        .wakes
                        .attending(session, attended.activity(session).as_ref())
                }),
                _ => None,
            };
            let work = match &view {
                Some(_) if store.team_repository(team.id)?.is_some() => {
                    Some(work_facts(store, team.id)?)
                }
                _ => None,
            };
            Ok(TeamFacts {
                name: team.name,
                score: team.score,
                view,
                session,
                work,
            })
        })
        .collect()
}

/// What the waiting view needs of the work of `team`, a team with work rules.
fn work_facts(store: &Store, team: TeamId) -> Result<WorkFacts, StoreError> {
    let (assignments, leases) = store.work_waiting(team)?;
    // A score that no longer checks names no role: `health` says why.
    let roles = match team_rules(store, team)? {
        Ok(checked) => Right::ALL
            .into_iter()
            .map(|right| {
                let roles = checked
                    .score
                    .roles_with(right)
                    .map(ToString::to_string)
                    .collect();
                (right, roles)
            })
            .collect(),
        Err(_) => BTreeMap::new(),
    };
    Ok(WorkFacts {
        assignments,
        leases,
        roles,
        open: store.open_work(team)?,
    })
}

/// `view`: what `status` reads, with each open team's latest page of mail; or, given a team and
/// a mail id, only that team's page of mail before it, so the view can page back through a
/// history of any length. Both or neither.
fn view(
    store: &Store,
    attended: &Attended,
    id: u64,
    args: &ViewArgs,
) -> Result<Served, StoreError> {
    match (&args.team, args.before) {
        (None, None) => {
            let teams = status(store, attended)?;
            let mut mail = Vec::new();
            for team in store.teams()?.into_iter().filter(|team| !team.closed) {
                let page = store.mail_page(team.id, None)?;
                mail.push(status::mail_page(team.name, &page));
            }
            Ok(Served::View { id, teams, mail })
        }
        (Some(team), Some(before)) => {
            // Named as `team.close` names it: an unknown or closed team is refused alike.
            let mine = store.human_memberships()?;
            let membership = match authorize::choose_team(Some(team), &mine) {
                Ok(membership) => membership,
                Err(refusal) => return Ok(Served::Answer(refused(id, &refusal))),
            };
            let page = store.mail_page(membership.team, Some(MailId::new(before)))?;
            let view = View {
                teams: Vec::new(),
                mail: vec![status::mail_page(team.clone(), &page)],
            };
            Ok(Served::Answer(Response::result(id, &view)))
        }
        (Some(_), None) | (None, Some(_)) => Ok(Served::Answer(Response::fault(
            Some(id),
            rpc_error::INVALID_PARAMS,
            "`view` takes a team and a mail id, for that team's mail before the mail, or neither",
        ))),
    }
}

/// `team.close`: marks the team closed, so it takes no call from now on, with its work in the
/// same transaction (FEAT-004 design, "Closing a team with work"), and hands its workers to
/// `workers` to stop.
fn close_team(store: &mut Store, id: u64, team: &str) -> Result<Served, StoreError> {
    let mine = store.human_memberships()?;
    let membership = match authorize::choose_team(Some(team), &mine) {
        Ok(membership) => membership,
        Err(refusal) => return Ok(Served::Answer(refused(id, &refusal))),
    };
    match store.close_team(membership.team) {
        Ok(closed) => {
            // A kill here leaves the team closed with its work, and its copies: the next start
            // removes them.
            crash_point("closed");
            Ok(Served::Close {
                id,
                team: membership.team,
                workers: closed.workers,
                unacknowledged: closed.unacknowledged,
            })
        }
        // Not reached: the membership read above is of an open team, on this thread.
        Err(StoreError::TeamClosed) => Ok(Served::Answer(refused(
            id,
            &Refusal::TeamClosed(team.to_owned()),
        ))),
        Err(e) => Err(e),
    }
}

/// This daemon's version, as `daemon.status` and `health` give it.
const DAEMON_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Why a team cannot decide calls.
enum TeamFault {
    ScoreMissing,
    /// The score text it keeps no longer checks.
    ScoreFails(Vec<descant_score::Finding>),
}

/// The rules of `team`, from the score text it keeps: what `health` reports on and every call
/// within the team is decided by.
fn team_rules(
    store: &Store,
    team: TeamId,
) -> Result<Result<descant_score::Checked, TeamFault>, StoreError> {
    let Some(text) = store.score_text(team)? else {
        return Ok(Err(TeamFault::ScoreMissing));
    };
    // The prompts it keeps are what it was founded with.
    let prompts: BTreeMap<String, String> = match store.team_prompts(team)? {
        None => BTreeMap::new(),
        Some(json) => match serde_json::from_str(&json) {
            Ok(prompts) => prompts,
            Err(e) => {
                return Ok(Err(TeamFault::ScoreFails(vec![descant_score::Finding {
                    line: 1,
                    column: 1,
                    message: format!("the prompt files kept with the team are not readable: {e}"),
                    alternatives: Vec::new(),
                }])));
            }
        },
    };
    Ok(descant_score::check_with(&text, &given(&prompts)).map_err(TeamFault::ScoreFails))
}

/// Prompt texts as [`descant_score::check_with`] takes them.
fn given(prompts: &BTreeMap<String, String>) -> descant_score::PromptFiles {
    prompts
        .iter()
        .map(|(path, text)| (path.clone(), Ok(text.clone())))
        .collect()
}

/// Ends the hold of `worker`, which `authorize` allowed `membership`'s participant to retry,
/// and has its mail offered again.
fn retry(
    store: &mut Store,
    id: u64,
    membership: &Membership,
    worker: ParticipantId,
    call: &Call,
) -> Result<Served, StoreError> {
    let by = membership.participant;
    let detail = format!(
        "worker {} was retried by participant {}: its mail is offered again",
        worker.get(),
        by.get()
    );
    if !store.retry(membership.team, worker, by, &detail)? {
        // Retried by another call since `authorize` read it.
        let refusal = authorize::Refusal::NotHeld(worker);
        return refuse_in_team(store, id, membership, call, &refusal).map(Served::Answer);
    }
    let retries = store.hold_of(worker)?.retries;
    let response = Response::result(
        id,
        &RetryResult {
            participant: worker.get(),
            retries,
        },
    );
    Ok(Served::Deliver(response, vec![worker]))
}

/// A call within `membership`'s team; `by_human` when the Human made it.
fn team_call(
    store: &mut Store,
    id: u64,
    membership: &Membership,
    by_human: bool,
    action: TeamAction<'_>,
    call: &Call,
) -> Result<Served, StoreError> {
    let answer = |response| Ok(Served::Answer(response));
    if let Call::Start(start) = call
        && start.args.role.is_some() == start.args.participant.is_some()
    {
        return answer(Response::fault(
            Some(id),
            rpc_error::INVALID_PARAMS,
            "`start` takes a role to start a new worker for, or a stopped worker's participant \
             id to start it again: one of the two",
        ));
    }
    let checked = match team_rules(store, membership.team)? {
        Ok(checked) => checked,
        Err(TeamFault::ScoreMissing) => {
            return answer(internal(id, "the team is gone from the state database"));
        }
        Err(TeamFault::ScoreFails(_)) => {
            let message = format!(
                "the score of team `{}` no longer checks; `descant health` says how to go on",
                membership.name
            );
            return answer(internal(id, &message));
        }
    };
    let rules = &checked.score;
    if let Some(act) = work_act(action)
        && !rules.has_work_rules()
    {
        return work_in_conversation(store, id, membership, call, act);
    }
    let members = store.members(membership.team)?;
    let decision = authorize::authorize(rules, &members, membership.participant, action);
    match (decision, call) {
        (Err(refusal), _) => {
            refuse_in_team(store, id, membership, call, &refusal).map(Served::Answer)
        }
        (Ok(Allowed::Send(recipient)), Call::Send(send)) => {
            let response = send_mail(store, id, membership, recipient, call, &send.args)?;
            Ok(Served::Deliver(response, vec![recipient]))
        }
        (Ok(Allowed::Start(role)), Call::Start(start)) => start_new(
            store,
            id,
            membership,
            by_human,
            &checked,
            &role,
            &start.args,
        ),
        (Ok(Allowed::StartAgain(_)), Call::Start(start))
            if start.args.agent.is_some() || start.args.model.is_some() =>
        {
            answer(Response::fault(
                Some(id),
                rpc_error::INVALID_PARAMS,
                "a worker started again runs the agent and model of its first start; to run \
                 another, start a new worker of the role",
            ))
        }
        // A worker that runs already is left running: `workers` decides, since only it knows.
        (Ok(Allowed::StartAgain(worker)), Call::Start(_)) => {
            start_plan(store, id, &checked, membership, worker)
        }
        (Ok(Allowed::Stop(worker)), Call::Stop(_)) => Ok(Served::Stop { id, worker }),
        (Ok(Allowed::Retry(worker)), Call::Retry(_)) => retry(store, id, membership, worker, call),
        (Ok(Allowed::CreateAssignment), Call::CreateAssignment(create)) => {
            let work = work_call(id, call, membership, rules, &members);
            work::create(store, &work, &create.args)
        }
        (Ok(Allowed::Dispatch(to)), Call::Dispatch(dispatch)) => {
            let work = work_call(id, call, membership, rules, &members);
            work::dispatch(store, &work, to, &dispatch.args)
        }
        (Ok(Allowed::Assignments), Call::Assignments(list)) => {
            let work = work_call(id, call, membership, rules, &members);
            work::list(store, &work, &list.args)
        }
        (Ok(Allowed::OnAssignment(_)), _) => {
            let work = work_call(id, call, membership, rules, &members);
            match call {
                Call::Ask(ask) => work::ask(store, &work, &ask.args),
                Call::Answer(answer) => work::answer(store, &work, &answer.args),
                Call::HandBack(hand_back) => work::hand_back(store, &work, &hand_back.args),
                Call::Verify(verify) => work::verify(store, &work, &verify.args),
                Call::Decide(decide) => work::decide(store, &work, &decide.args),
                Call::Abandon(abandon) => work::abandon(store, &work, &abandon.args),
                Call::Reclaim(reclaim) => work::reclaim(store, &work, &reclaim.args),
                _ => unreachable!("`Call::action` maps only the acts on one assignment here"),
            }
        }
        (Ok(Allowed::Describe(reach)), Call::TeamDescribe(_)) => {
            describe(store, id, membership, &checked, reach).map(Served::Answer)
        }
        (Ok(_), _) => {
            unreachable!("`authorize` answers each action with its own allowance")
        }
    }
}

fn work_call<'a>(
    id: u64,
    call: &'a Call,
    membership: &'a Membership,
    score: &'a descant_domain::score::Score,
    members: &'a [authorize::Member],
) -> work::WorkCall<'a> {
    work::WorkCall {
        id,
        call,
        membership,
        score,
        members,
    }
}

/// `team.describe`: what the caller may reach in its team, and its role card.
fn describe(
    store: &Store,
    id: u64,
    membership: &Membership,
    checked: &descant_score::Checked,
    reach: authorize::Reach,
) -> Result<Response, StoreError> {
    let rules = &checked.score;
    Ok(Response::result(
        id,
        &TeamDescription {
            team: membership.name.clone(),
            participant: membership.participant.get(),
            role: reach.role.to_string(),
            may_message: reach
                .participants
                .into_iter()
                .map(|(participant, role)| Reachable {
                    participant: participant.get(),
                    role: role.to_string(),
                })
                .collect(),
            may_message_roles: reach.may_message.iter().map(ToString::to_string).collect(),
            may_start: reach.may_start.iter().map(ToString::to_string).collect(),
            roles: rules
                .roles()
                .keys()
                .map(|role| RoleEntry {
                    role: role.to_string(),
                    description: checked
                        .cards
                        .roles
                        .get(role)
                        .and_then(|c| c.description.clone()),
                })
                .collect(),
            card: card_of(
                store,
                checked,
                membership,
                membership.participant,
                &reach.role,
            )?,
        },
    ))
}

/// `start` of a new worker for `role`, which the score allows: with what the Human named, if
/// anything, and otherwise what `config.toml` sets (FEAT-002/WP-026).
fn start_new(
    store: &mut Store,
    id: u64,
    membership: &Membership,
    by_human: bool,
    checked: &descant_score::Checked,
    role: &RoleName,
    args: &StartArgs,
) -> Result<Served, StoreError> {
    let rules = &checked.score;
    let named = match named_agent(args, by_human) {
        Ok(named) => named,
        Err(message) => {
            return Ok(Served::Answer(Response::fault(
                Some(id),
                rpc_error::INVALID_PARAMS,
                message,
            )));
        }
    };
    // `config.toml` is read only for what the Human did not name.
    let agent = match named.agent {
        Some(agent) => agent,
        None => match config::load() {
            Ok(config) => config.worker(role).agent,
            Err(e) => return Ok(Served::Answer(internal(id, &e))),
        },
    };
    // Kept with the worker when anything was named: a model named alone is for the
    // agent `config.toml` sets now, whatever it says by the next start.
    let chosen = (named.agent.is_some() || named.model.is_some()).then(|| Chosen {
        agent: agent.name().to_owned(),
        model: named.model,
    });
    let isolation = rules
        .role(role)
        .map_or(Isolation::None, |role| role.isolation);
    let worker = store.add_worker(
        membership.team,
        role.as_str(),
        agent.name(),
        chosen.as_ref(),
        membership.participant,
        isolation.name(),
    )?;
    start_plan(store, id, checked, membership, worker)
}

/// What the Human named for a new worker in `start` (FEAT-002/WP-026); `config.toml` decides
/// what is left `None`.
struct Named {
    agent: Option<Agent>,
    model: Option<String>,
}

/// The agent and model named in `args`, checked.
///
/// # Errors
///
/// What is wrong with the call, in words for the caller: a worker naming an agent or a model,
/// which run on the Human's account; an agent Descant does not know; or a model that is not a
/// model name, as `config.toml` would also refuse it.
fn named_agent(args: &StartArgs, by_human: bool) -> Result<Named, String> {
    if (args.agent.is_some() || args.model.is_some()) && !by_human {
        return Err(
            "only the Human names the agent or model a worker runs; a worker's start \
                    runs what the Human's `config.toml` sets for the role"
                .to_owned(),
        );
    }
    let agent = match args.agent.as_deref() {
        None => None,
        Some(name) => Some(Agent::from_name(name).ok_or_else(|| {
            let known: Vec<&str> = Agent::ALL.iter().map(|agent| agent.name()).collect();
            format!("no agent `{name}`; the agents are {}", known.join(", "))
        })?),
    };
    if let Some(model) = args.model.as_deref()
        && !descant_agents::config::is_model_name(model)
    {
        return Err(format!(
            "`{model}` is not a model name: a model is not empty and does not start with `-`"
        ));
    }
    Ok(Named {
        agent,
        model: args.model.clone(),
    })
}

/// What starting `worker` needs: its row and the permission behaviour its role chose.
fn start_plan(
    store: &Store,
    id: u64,
    checked: &descant_score::Checked,
    membership: &Membership,
    worker: ParticipantId,
) -> Result<Served, StoreError> {
    let rules = &checked.score;
    let Some(worker) = store.worker(worker)? else {
        return Ok(Served::Answer(internal(
            id,
            "the worker is gone from the state database",
        )));
    };
    let (permissions, isolation) = rules
        .role(&worker.role)
        .map_or((Permissions::Refuse, Isolation::None), |role| {
            (role.permissions, role.isolation)
        });
    let card = card_of(store, checked, membership, worker.id, &worker.role)?;
    // Chosen at each start from the role, as the score the team keeps gives it.
    let tools = Tool::list(&Tool::of_role(rules, &worker.role));
    // A worker whose role may write starts in a copy of its own (D-011).
    let writes = if rules.may(&worker.role, Right::Write) {
        work::repository(store, worker.team)?
    } else {
        None
    };
    Ok(Served::Start {
        id,
        plan: StartPlan {
            worker,
            permissions,
            isolation,
            card,
            tools,
            writes,
        },
    })
}

/// The role card of `participant`, in `role` of `membership`'s team (D-015): Descant's team
/// text, then the score's common prompt and the role's own.
fn card_of(
    store: &Store,
    checked: &descant_score::Checked,
    membership: &Membership,
    participant: ParticipantId,
    role: &RoleName,
) -> Result<String, StoreError> {
    let score_name = store
        .teams()?
        .into_iter()
        .find(|t| t.id == membership.team)
        .map(|t| t.score)
        .unwrap_or_default();
    Ok(card_text(
        checked,
        &membership.name,
        &score_name,
        participant,
        role,
    ))
}

/// [`card_of`] once the team's names are known.
pub(crate) fn card_text(
    checked: &descant_score::Checked,
    team: &str,
    score_name: &str,
    participant: ParticipantId,
    role: &RoleName,
) -> String {
    let descriptions: BTreeMap<RoleName, String> = checked
        .cards
        .roles
        .iter()
        .filter_map(|(r, c)| c.description.clone().map(|d| (r.clone(), d)))
        .collect();
    let holder = descant_domain::card::Holder {
        team,
        score_name,
        participant,
        role,
    };
    let text = descant_domain::card::team_text(&checked.score, holder, &descriptions);
    let own = checked
        .cards
        .roles
        .get(role)
        .and_then(|c| c.prompt.as_deref());
    descant_domain::card::card(&text, checked.cards.common.as_deref(), own)
}

fn send_mail(
    store: &mut Store,
    id: u64,
    membership: &Membership,
    recipient: ParticipantId,
    call: &Call,
    args: &SendArgs,
) -> Result<Response, StoreError> {
    let mail = NewMail {
        team: membership.team,
        sender: membership.participant,
        recipient,
        client_id: ClientId::new(args.client_id.as_str()),
        body: Body::new(args.body.as_str()),
        label: Label {
            kind: args.kind.map(Into::into),
            reply_to: args.reply_to.map(MailId::new),
        },
    };
    let (mail, repeated) = match store.send(&mail) {
        Ok(Sent::Recorded(mail)) => (mail, false),
        Ok(Sent::Repeated(mail)) => (mail, true),
        Err(StoreError::ClientIdReused(first)) => {
            let refusal = Refusal::ClientIdReused {
                client_id: args.client_id.clone(),
                first,
            };
            return refuse_in_team(store, id, membership, call, &refusal);
        }
        Err(StoreError::UnknownMail(named)) => {
            let refusal = Refusal::UnknownMail(named.get());
            return refuse_in_team(store, id, membership, call, &refusal);
        }
        Err(e) => return Err(e),
    };
    // A kill here leaves a mail recorded whose sender never heard of it (AC-001): sending it
    // again with the same client id finds it.
    crash_point("send");
    Ok(Response::result(
        id,
        &SendResult {
            mail: mail.get(),
            repeated,
        },
    ))
}

/// `team.found`; from `session`, the session then attends the team.
fn found_team(
    store: &mut Store,
    id: u64,
    args: &FoundArgs,
    session: Option<SessionId>,
) -> Result<Response, StoreError> {
    let invalid = |message: String| Response::fault(Some(id), rpc_error::INVALID_PARAMS, message);
    // Only the files the score names are kept; each is checked again here, sizes and lines
    // included, since a client can send anything.
    let named = descant_score::prompt_files(&args.score_text);
    let prompts: BTreeMap<String, String> = args
        .prompts
        .iter()
        .filter(|(path, _)| named.contains(path))
        .map(|(path, text)| (path.clone(), text.clone()))
        .collect();
    let checked = match descant_score::check_with(&args.score_text, &given(&prompts)) {
        Ok(checked) => checked,
        Err(findings) => {
            let listed: Vec<String> = findings.iter().map(ToString::to_string).collect();
            return Ok(invalid(format!(
                "score `{}` has findings; `descant score check` shows them:\n{}",
                args.score,
                listed.join("\n")
            )));
        }
    };
    let taken: Vec<String> = store.teams()?.into_iter().map(|t| t.name).collect();
    let name = match team::name_team(&args.score, args.name.as_deref(), &taken) {
        Ok(name) => name,
        Err(fault) => return Ok(invalid(fault.to_string())),
    };
    if !std::path::Path::new(&args.directory).is_absolute() {
        return Ok(invalid(format!(
            "the team's directory must be an absolute path, not `{}`",
            args.directory
        )));
    }
    // A team with work rules works in the Git repository its directory is in (FEAT-004);
    // a conversation-only one needs none.
    let repository = if checked.score.has_work_rules() {
        match work::found_in(id, &args.directory) {
            Ok(repository) => Some(repository),
            Err(response) => return Ok(response),
        }
    } else {
        None
    };
    let founder = checked.score.founder().clone();
    let kept = if prompts.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&prompts).expect("a map of strings serializes"))
    };
    let (_, participant) = store.found_team_in(&NewTeam {
        name: &name,
        score: &args.score,
        score_text: &args.score_text,
        prompts: kept.as_deref(),
        founder: founder.as_str(),
        directory: &args.directory,
        repository: repository
            .as_ref()
            .map(|(top, git_dir)| (top.as_str(), git_dir.as_str())),
    })?;
    if let Some(session) = session {
        sessions::attend(store, session, Some(participant))?;
    }
    let card = card_text(&checked, &name, &args.score, participant, &founder);
    Ok(Response::result(
        id,
        &FoundResult {
            team: name,
            participant: participant.get(),
            role: founder.to_string(),
            card,
        },
    ))
}

/// Appends a refusal within a team to its record, then answers it: the record names only what
/// [`Refusal::for_record`] allows.
fn refuse_in_team(
    store: &mut Store,
    id: u64,
    membership: &Membership,
    call: &Call,
    refusal: &Refusal,
) -> Result<Response, StoreError> {
    let code = descant_protocol::Refusal::from(refusal).code();
    let detail = format!("{code}: {}: {}", call.method(), refusal.for_record());
    store.append_record(
        membership.team,
        Some(membership.participant),
        RecordKind::Refusal,
        &detail,
    )?;
    Ok(refused(id, refusal))
}

fn refused(id: u64, refusal: &Refusal) -> Response {
    Response::refused(Some(id), refusal.into(), refusal.to_string())
}

pub(crate) fn internal(id: u64, message: &str) -> Response {
    eprintln!("descant daemon: {message}");
    Response::fault(Some(id), rpc_error::INTERNAL, message)
}
