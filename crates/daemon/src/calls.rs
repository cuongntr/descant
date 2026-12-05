//! Serving a call once `hello` is said, on the writer's thread (FEAT-002 design,
//! "Enforcement"). Each call is resolved to its caller from the credential, mapped to the
//! `domain` action it asks for, decided there, and only then served. A call refused within a team
//! has the refusal appended to the team's record before the reply is sent, so the reply never
//! tells of a refusal the record does not hold.

use descant_domain::authorize::{
    self, Action, Allowed, Membership, Principal, Refusal, TeamAction,
};
use descant_domain::ids::{ClientId, ParticipantId};
use descant_domain::mail::Body;
use descant_domain::score::RoleName;
use descant_protocol::{
    Call, Credential, DaemonStatus, FoundArgs, FoundResult, PROTOCOL_VERSION, Refusal as Code,
    Response, SendArgs, SendResult, Stopping, TeamSummary, rpc_error,
};
use descant_store::{NewMail, RecordKind, Sent, Store, StoreError};

use crate::credential;

/// Who called, with the teams it is in.
enum Caller {
    Human,
    Worker(Membership),
}

impl Caller {
    fn principal(&self) -> Principal {
        match self {
            Self::Human => Principal::Human,
            Self::Worker(m) => Principal::Worker(m.participant),
        }
    }

    fn memberships(&self, store: &Store) -> Result<Vec<Membership>, StoreError> {
        match self {
            Self::Human => store.human_memberships(),
            Self::Worker(m) => Ok(vec![m.clone()]),
        }
    }
}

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
    let Some(caller) = caller(store, human, call.credential())? else {
        return Ok(refused(id, &Refusal::NotRegistered));
    };
    match call.action() {
        Action::Open => Ok(Response::fault(
            Some(id),
            rpc_error::INVALID_REQUEST,
            "hello was already said on this connection",
        )),
        Action::Daemon(action) => match authorize::authorize_daemon(caller.principal(), action) {
            Err(refusal) => Ok(refused(id, &refusal)),
            Ok(()) => daemon_call(store, id, call),
        },
        Action::Team { team, action } => {
            let mine = caller.memberships(store)?;
            let membership = match authorize::choose_team(team, &mine) {
                Ok(membership) => membership,
                Err(refusal) => return Ok(refused(id, &refusal)),
            };
            team_call(store, id, membership, action, call)
        }
    }
}

/// The caller a credential belongs to; `None` when there is no credential or it is no one's.
fn caller(
    store: &Store,
    human: &[u8; 32],
    presented: Option<&Credential>,
) -> Result<Option<Caller>, StoreError> {
    let Some(presented) = presented else {
        return Ok(None);
    };
    if credential::matches(presented, human) {
        return Ok(Some(Caller::Human));
    }
    Ok(store
        .worker_by_credential(&credential::hash(presented))?
        .map(Caller::Worker))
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
                    daemon: env!("CARGO_PKG_VERSION").to_owned(),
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
        Call::TeamFound(found) => found_team(store, id, &found.args),
        Call::Hello(_) | Call::Send(_) | Call::Start(_) => {
            unreachable!("`Call::action` maps only daemon methods to `Action::Daemon`")
        }
    }
}

/// A call within `membership`'s team.
fn team_call(
    store: &mut Store,
    id: u64,
    membership: &Membership,
    action: TeamAction<'_>,
    call: &Call,
) -> Result<Response, StoreError> {
    let Some(text) = store.score_text(membership.team)? else {
        return Ok(internal(id, "the team is gone from the state database"));
    };
    let Ok(rules) = descant_score::check(&text) else {
        let message = format!("the score of team `{}` no longer checks", membership.name);
        return Ok(internal(id, &message));
    };
    let members = store.members(membership.team)?;
    let decision = authorize::authorize(&rules, &members, membership.participant, action);
    match (decision, call) {
        (Err(refusal), _) => {
            let detail = format!("{}: {}", call.method(), refusal.for_record());
            record(store, membership, (&refusal).into(), &detail)?;
            Ok(refused(id, &refusal))
        }
        (Ok(Allowed::Send(recipient)), Call::Send(send)) => {
            send_mail(store, id, membership, recipient, &send.args)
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
    args: &SendArgs,
) -> Result<Response, StoreError> {
    let mail = NewMail {
        team: membership.team,
        sender: membership.participant,
        recipient,
        client_id: ClientId::new(args.client_id.as_str()),
        body: Body::new(args.body.as_str()),
    };
    match store.send(&mail) {
        Ok(Sent::Recorded(mail)) => Ok(Response::result(
            id,
            &SendResult {
                mail: mail.get(),
                repeated: false,
            },
        )),
        Ok(Sent::Repeated(mail)) => Ok(Response::result(
            id,
            &SendResult {
                mail: mail.get(),
                repeated: true,
            },
        )),
        Err(StoreError::ClientIdReused(first)) => {
            let message = format!(
                "client id `{}` was used for mail {} with another recipient or text; give this \
                 mail a new one",
                args.client_id,
                first.get()
            );
            // The record names the first mail, not the identifier, which the caller wrote.
            let detail = format!(
                "send: the client id of mail {} was used again for another mail",
                first.get()
            );
            record(store, membership, Code::ClientIdReused, &detail)?;
            Ok(Response::refused(Some(id), Code::ClientIdReused, message))
        }
        Err(e) => Err(e),
    }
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
    let name = match &args.name {
        Some(name) if !valid_team_name(name) => return Ok(invalid(bad_name(name))),
        Some(name) if taken.contains(name) => {
            return Ok(invalid(format!("a team named `{name}` exists already")));
        }
        Some(name) => name.clone(),
        None if !valid_team_name(&args.score) => {
            return Ok(invalid(format!(
                "{}; give the team a name",
                bad_name(&args.score)
            )));
        }
        // One of the first `taken.len() + 1` names is free, unless the suffix makes it too
        // long.
        None => match (1..=taken.len() + 1)
            .map(|n| match n {
                1 => args.score.clone(),
                n => format!("{}-{n}", args.score),
            })
            .find(|name| !taken.contains(name))
        {
            Some(name) if valid_team_name(&name) => name,
            Some(_) | None => {
                return Ok(invalid(format!(
                    "a team named after score `{}` would be too long; give the team a name",
                    args.score
                )));
            }
        },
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

/// A team name follows the rule of a role name: lowercase letters, digits and `-`, starting
/// with a letter; and is at most 64 bytes.
fn valid_team_name(name: &str) -> bool {
    name.len() <= 64 && RoleName::new(name).is_some()
}

fn bad_name(name: &str) -> String {
    format!(
        "`{name}` is not a team name: use lowercase letters, digits and `-`, starting with a \
         letter, at most 64"
    )
}

fn record(
    store: &mut Store,
    membership: &Membership,
    code: Code,
    detail: &str,
) -> Result<(), StoreError> {
    let detail = format!("{}: {detail}", code.code());
    store.append_record(
        membership.team,
        Some(membership.participant),
        RecordKind::Refusal,
        &detail,
    )
}

fn refused(id: u64, refusal: &Refusal) -> Response {
    Response::refused(Some(id), refusal.into(), refusal.to_string())
}

fn internal(id: u64, message: &str) -> Response {
    eprintln!("descant daemon: {message}");
    Response::fault(Some(id), rpc_error::INTERNAL, message)
}
