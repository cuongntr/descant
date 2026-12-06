//! Serving a call once `hello` is said, on the writer's thread (FEAT-002 design,
//! "Enforcement"). Each call is resolved to its caller from the credential, mapped to the
//! `domain` action it asks for, decided there, and only then served. A call refused within a team
//! has the refusal appended to the team's record before the reply is sent, so the reply never
//! tells of a refusal the record does not hold.

use descant_domain::authorize::{
    self, Action, Allowed, Membership, Principal, Refusal, TeamAction,
};
use descant_domain::ids::{ClientId, ParticipantId, TeamId};
use descant_domain::mail::Body;
use descant_domain::score::RoleName;
use descant_domain::team;
use descant_protocol::{
    Call, Credential, DaemonStatus, FoundArgs, FoundResult, Health, PROTOCOL_VERSION, Problem,
    Response, SendArgs, SendResult, Stopping, TeamHealth, TeamSummary, rpc_error,
};
use descant_store::{NewMail, RecordKind, Sent, Store, StoreError};

use crate::credential;

/// The answer to a call after `hello`.
pub(crate) fn serve(store: &mut Store, human: &[u8; 32], id: u64, call: &Call) -> Response {
    match decide(store, human, id, call) {
        Ok(response) => response,
        Err(e) => internal(id, &format!("the state database: {e}")),
    }
}

fn decide(
    store: &mut Store,
    human: &[u8; 32],
    id: u64,
    call: &Call,
) -> Result<Response, StoreError> {
    let Some(principal) = principal(store, human, call.credential())? else {
        return Ok(refused(id, &Refusal::NotRegistered));
    };
    match call.action() {
        Action::Open => Ok(Response::fault(
            Some(id),
            rpc_error::INVALID_REQUEST,
            "hello was already said on this connection",
        )),
        Action::Daemon(action) => match authorize::authorize_daemon(&principal, action) {
            Err(refusal) => Ok(refused(id, &refusal)),
            Ok(()) => daemon_call(store, id, call),
        },
        Action::Team { team, action } => {
            let mine = match principal {
                Principal::Human => store.human_memberships()?,
                Principal::Worker(membership) => vec![membership],
            };
            let membership = match authorize::choose_team(team, &mine) {
                Ok(membership) => membership,
                Err(refusal) => return Ok(refused(id, &refusal)),
            };
            team_call(store, id, membership, action, call)
        }
    }
}

/// Who a credential belongs to; `None` when there is no credential or it is no one's.
fn principal(
    store: &Store,
    human: &[u8; 32],
    presented: Option<&Credential>,
) -> Result<Option<Principal>, StoreError> {
    let Some(presented) = presented else {
        return Ok(None);
    };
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
                        })
                        .collect(),
                },
            ))
        }
        Call::DaemonStop(_) => Ok(Response::result(id, &Stopping {})),
        Call::Health(_) => health(store).map(|health| Response::result(id, &health)),
        Call::TeamFound(found) => found_team(store, id, &found.args),
        Call::Hello(_) | Call::Send(_) | Call::Start(_) => {
            unreachable!("`Call::action` maps only daemon methods to `Action::Daemon`")
        }
    }
}

/// `health`: the daemon itself, and each team whose score no longer checks. A team is decided
/// by the score text it keeps, so a newer Descant that reads that text differently leaves the
/// team unable to decide anything. No agent is supported yet (FEAT-002/WP-010).
fn health(store: &Store) -> Result<Health, StoreError> {
    let mut teams = Vec::new();
    for team in store.teams()? {
        let problem = match team_rules(store, team.id)? {
            Ok(_) => None,
            Err(TeamFault::ScoreMissing) => Some(Problem {
                what: "its score is missing from the state database".to_owned(),
                fix: "found a new team; this one cannot decide any call, and stays listed here \
                      until teams can be closed"
                    .to_owned(),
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
                     call, and stays listed here until teams can be closed",
                    team.score, team.name
                ),
            }),
        };
        teams.push(TeamHealth {
            name: team.name,
            score: team.score,
            problem,
        });
    }
    Ok(Health {
        pid: std::process::id(),
        daemon: DAEMON_VERSION.to_owned(),
        protocol: PROTOCOL_VERSION,
        teams,
        agents: Vec::new(),
    })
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
) -> Result<Result<descant_domain::score::Score, TeamFault>, StoreError> {
    Ok(match store.score_text(team)? {
        None => Err(TeamFault::ScoreMissing),
        Some(text) => descant_score::check(&text).map_err(TeamFault::ScoreFails),
    })
}

/// A call within `membership`'s team.
fn team_call(
    store: &mut Store,
    id: u64,
    membership: &Membership,
    action: TeamAction<'_>,
    call: &Call,
) -> Result<Response, StoreError> {
    let rules = match team_rules(store, membership.team)? {
        Ok(rules) => rules,
        Err(TeamFault::ScoreMissing) => {
            return Ok(internal(id, "the team is gone from the state database"));
        }
        Err(TeamFault::ScoreFails(_)) => {
            let message = format!(
                "the score of team `{}` no longer checks; `descant health` says how to go on",
                membership.name
            );
            return Ok(internal(id, &message));
        }
    };
    let members = store.members(membership.team)?;
    let decision = authorize::authorize(&rules, &members, membership.participant, action);
    match (decision, call) {
        (Err(refusal), _) => refuse_in_team(store, id, membership, call, &refusal),
        (Ok(Allowed::Send(recipient)), Call::Send(send)) => {
            send_mail(store, id, membership, recipient, call, &send.args)
        }
        (Ok(Allowed::Start(role)), Call::Start(_)) => Ok(start_not_served(id, &role)),
        (Ok(_), _) => {
            unreachable!("`authorize` answers a send with a send and a start with a start")
        }
    }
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
        Err(e) => return Err(e),
    };
    Ok(Response::result(
        id,
        &SendResult {
            mail: mail.get(),
            repeated,
        },
    ))
}

/// An allowed start, until the daemon starts workers.
fn start_not_served(id: u64, role: &RoleName) -> Response {
    let message = format!(
        "the score allows starting role `{role}`, but this daemon does not start workers yet"
    );
    Response::fault(Some(id), rpc_error::METHOD_NOT_FOUND, message)
}

fn found_team(store: &mut Store, id: u64, args: &FoundArgs) -> Result<Response, StoreError> {
    let invalid = |message: String| Response::fault(Some(id), rpc_error::INVALID_PARAMS, message);
    let rules = match descant_score::check(&args.score_text) {
        Ok(rules) => rules,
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
    let founder = rules.founder();
    let (_, participant) =
        store.found_team(&name, &args.score, &args.score_text, founder.as_str())?;
    Ok(Response::result(
        id,
        &FoundResult {
            team: name,
            participant: participant.get(),
            role: founder.to_string(),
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
