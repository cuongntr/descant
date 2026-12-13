//! Who may do what (FEAT-002 design, "Enforcement" and "Control methods").
//!
//! The daemon resolves a call's credential to a [`Principal`], maps the call to an [`Action`]
//! (one exhaustive match in `protocol`), and asks this module. Methods of the daemon itself are
//! the Human's alone ([`authorize_daemon`]); a call in a team is first placed in one of the
//! caller's teams ([`choose_team`]), then decided by [`authorize`] against the team's score and
//! members. Nothing here reads the store: the shell gives the facts and acts on the answer.

use std::fmt;

use crate::assignment::Act;
use crate::ids::{MailId, ParticipantId, ParticipantKind, SessionId, TeamId};
use crate::mail::MailKind;
use crate::score::{RoleName, Score};
use crate::turn::MAX_RETRIES;

/// Who a call comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    /// The Human: one principal, a participant in every team it founds.
    Human,
    /// A worker: one participant of one team.
    Worker(Membership),
    /// An attended session (FEAT-003): it acts as the Human's participant of the team it
    /// attends, and of no other.
    Session {
        /// The session.
        session: SessionId,
        /// The Human's participant it attends, if any.
        attends: Option<Membership>,
    },
}

/// What a call asks for. Every method of the control channel maps to one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action<'a> {
    /// `hello`, which comes before any credential.
    Open,
    /// A method of the daemon itself.
    Daemon(DaemonAction),
    /// A method of an attended session about itself (FEAT-003).
    Session(SessionAction<'a>),
    /// A method within one team.
    Team {
        /// The team the call names, if any.
        team: Option<&'a str>,
        /// What the caller asks to do there.
        action: TeamAction<'a>,
    },
}

/// The methods of the daemon itself, the Human's alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonAction {
    /// Read the daemon's state.
    Inspect,
    /// Stop the daemon.
    Stop,
    /// Found a team from a score.
    FoundTeam,
    /// Close a team.
    CloseTeam,
}

/// What an attended session asks about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionAction<'a> {
    /// Register, if the daemon does not know the session yet.
    Register,
    /// End: the session stops attending.
    End,
    /// Attend one of the Human's open teams.
    Attend {
        /// The team as the caller named it.
        team: &'a str,
    },
    /// A turn of the session started.
    TurnStart,
    /// A turn of the session ended.
    TurnEnd,
    /// Wait to be woken while idle with mail pending.
    Wait,
    /// Report an input the session's hook or extension could not read.
    Fault,
}

/// What a participant asks to do within its team.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamAction<'a> {
    /// Send a mail to a participant id or a role name.
    Send {
        /// The recipient as the caller wrote it.
        to: &'a str,
        /// The kind the caller gave the mail, if any.
        kind: Option<MailKind>,
    },
    /// Start a worker for a role.
    Start {
        /// The role as the caller wrote it.
        role: &'a str,
    },
    /// Start a stopped worker again, with its id, role and pending mail.
    StartAgain {
        /// The participant id as the caller wrote it.
        participant: u64,
    },
    /// Stop a worker.
    Stop {
        /// The participant id as the caller wrote it.
        participant: u64,
    },
    /// End the hold of a worker held after failed turns, and offer its batch again (CHG-001,
    /// decision 5).
    Retry {
        /// The participant id as the caller wrote it.
        participant: u64,
    },
    /// Learn the team: one's own role, and whom one may message or start.
    Describe,
    /// Create an assignment (FEAT-004): the right is decided by `assignment::create`.
    CreateAssignment,
    /// Dispatch an assignment to a participant, by id or by a role one participant holds; the
    /// right is decided by `assignment::dispatch`. Notices follow the work rights, not
    /// `may_message`, so no route is checked.
    Dispatch {
        /// The assignee as the caller wrote it.
        to: &'a str,
    },
    /// List the team's assignments, or one with its history (`assignment::list` decides).
    Assignments,
    /// Act on one assignment: ask, answer, hand back, decide or abandon. The act is decided by
    /// `assignment::may_act` and then its own function; notices follow the work rights, not
    /// `may_message`, so no route is checked.
    OnAssignment(Act),
}

/// One participant of a team, as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Its id.
    pub id: ParticipantId,
    /// The role it holds.
    pub role: RoleName,
    /// The Human or a worker.
    pub kind: ParticipantKind,
    /// The participant that started it; `None` for the Human.
    pub started_by: Option<ParticipantId>,
    /// Whether it is a worker held after failed turns (CHG-001).
    pub held: bool,
    /// Its retries since its last completed turn.
    pub retries: u32,
}

/// A team a principal takes part in, and its participant there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Membership {
    /// The team.
    pub team: TeamId,
    /// The team's name.
    pub name: String,
    /// The principal's participant in it.
    pub participant: ParticipantId,
    /// Whether the team is closed: then it takes no call.
    pub closed: bool,
}

/// What an allowed call may go on to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Allowed {
    /// Record the mail for this participant.
    Send(ParticipantId),
    /// Start a worker for this role.
    Start(RoleName),
    /// Start this stopped worker again; nothing to do when it runs.
    StartAgain(ParticipantId),
    /// Stop this worker; nothing to do when it is stopped.
    Stop(ParticipantId),
    /// End this held worker's hold.
    Retry(ParticipantId),
    /// Answer with what the caller may reach in its team.
    Describe(Reach),
    /// Create an assignment, as `assignment::create` decides.
    CreateAssignment,
    /// Dispatch an assignment to this participant, as `assignment::dispatch` decides.
    Dispatch(ParticipantId),
    /// List assignments, as `assignment::list` decides.
    Assignments,
    /// Act on one assignment, as `assignment::may_act` and the act's function decide.
    OnAssignment(Act),
}

/// What a participant may reach in its team under the score: the participants and roles it may
/// message, and the roles it may start. A start may still be refused when a limit is reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    /// Its own role.
    pub role: RoleName,
    /// The participants it may message, in the order they joined, with their roles.
    pub participants: Vec<(ParticipantId, RoleName)>,
    /// The roles it may message.
    pub may_message: Vec<RoleName>,
    /// The roles it may start.
    pub may_start: Vec<RoleName>,
}

/// Why a call is refused. Each maps to one stable code of the control channel; the words are
/// for people and name no mail text and no credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// No credential, or one that belongs to no participant.
    NotRegistered,
    /// A method of the daemon itself, called with a worker's credential or by a session.
    HumanOnly(DaemonAction),
    /// A method of an attended session, called by the Human or a worker.
    SessionOnly,
    /// The call names a team the caller is not in.
    NotAMember(String),
    /// The call names a closed team.
    TeamClosed(String),
    /// The call names no team and the caller is in none.
    InNoTeam,
    /// The calling session attends nothing since a newer one took its place in this team.
    Replaced(String),
    /// The call names no team and the caller is in several.
    TeamNeeded(Vec<String>),
    /// No participant or role of the team matches the recipient.
    UnknownRecipient(String),
    /// The recipient names a role that several participants hold.
    AmbiguousRecipient {
        /// The role.
        role: RoleName,
        /// The participants that hold it.
        holders: Vec<ParticipantId>,
    },
    /// The score has no such role.
    UnknownRole(String),
    /// The score does not let the sender's role message the recipient's.
    RouteNotAllowed {
        /// The sender's role.
        from: RoleName,
        /// The recipient's role.
        to: RoleName,
    },
    /// The score does not let the caller's role start that role.
    StartNotAllowed {
        /// The caller's role.
        from: RoleName,
        /// The role to start.
        role: RoleName,
    },
    /// The caller may not stop, or start again, a worker it did not start.
    NotItsStarter {
        /// The worker.
        participant: ParticipantId,
    },
    /// The role already has as many participants as the score allows.
    RoleFull {
        /// The role.
        role: RoleName,
        /// Its `max_instances`.
        max: u32,
    },
    /// The team already has as many participants as the score allows.
    TeamFull {
        /// The score's `max_participants`.
        max: u32,
    },
    /// The sender's client identifier was used before for another mail.
    ClientIdReused {
        /// The identifier, as the sender wrote it.
        client_id: String,
        /// The mail it was first used for.
        first: MailId,
    },
    /// The kind is not one a participant may give its mail in this team: `alert` anywhere, and
    /// `task`, `handback` and `rework` in a team with work rules.
    KindReserved {
        /// The kind.
        kind: MailKind,
        /// Whether the team's score has work rules.
        work_rules: bool,
    },
    /// The mail named in `reply_to` is not one the sender sent or received in this team, or
    /// does not exist; the two are not told apart.
    UnknownMail(u64),
    /// The worker named for a retry is not held.
    NotHeld(ParticipantId),
    /// The worker was retried [`MAX_RETRIES`] times since its last completed turn: only the
    /// Human may retry it again.
    RetriesExhausted {
        /// The worker.
        participant: ParticipantId,
        /// Its retries since its last completed turn.
        retries: u32,
    },
}

/// The work tool that writes mail of a reserved `kind` in a team with work rules.
fn work_tool(kind: MailKind) -> &'static str {
    match kind {
        MailKind::Task => "dispatch",
        MailKind::Handback => "hand_back",
        MailKind::Rework | MailKind::Ask | MailKind::Note | MailKind::Alert => "decide",
    }
}

impl fmt::Display for Refusal {
    // One arm per refusal: the closed list reads best whole.
    #[allow(clippy::too_many_lines)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRegistered => f.write_str(
                "the credential belongs to no participant; the Human's is `human.credential` in \
                 the state directory, a worker's is given to it when it starts",
            ),
            Self::HumanOnly(action) => {
                let what = match action {
                    DaemonAction::Inspect => "read the daemon's state",
                    DaemonAction::Stop => "stop the daemon",
                    DaemonAction::FoundTeam => "found a team",
                    DaemonAction::CloseTeam => "close a team",
                };
                write!(
                    f,
                    "only the Human may {what}, from the command line; a worker's credential or \
                     a session is not registered for it"
                )
            }
            Self::SessionOnly => f.write_str(
                "only an attended session, through Descant's hooks, server or extension, calls \
                 this method",
            ),
            Self::NotAMember(team) => write!(f, "you are not in a team named `{team}`"),
            Self::TeamClosed(team) => write!(
                f,
                "team `{team}` is closed and takes no call; `descant status` lists the open ones"
            ),
            Self::InNoTeam => {
                f.write_str("you are in no team; found one with `descant team found <score>`")
            }
            Self::Replaced(team) => write!(
                f,
                "another session now attends team `{team}` in this one's place; attend it again \
                 to take it back"
            ),
            Self::TeamNeeded(teams) => write!(
                f,
                "you are in several teams; name one with `--team` ({})",
                teams.join(", ")
            ),
            Self::UnknownRecipient(to) => write!(
                f,
                "no participant or role of the team is `{to}`; name a participant id or a role \
                 that has a participant"
            ),
            Self::AmbiguousRecipient { role, holders } => {
                let ids: Vec<String> = holders.iter().map(|p| p.get().to_string()).collect();
                write!(
                    f,
                    "several participants hold role `{role}`; name one by id ({})",
                    ids.join(", ")
                )
            }
            Self::UnknownRole(role) => write!(f, "the team's score has no role `{role}`"),
            Self::RouteNotAllowed { from, to } => {
                write!(
                    f,
                    "the score does not let role `{from}` message role `{to}`"
                )
            }
            Self::StartNotAllowed { from, role } => {
                write!(
                    f,
                    "the score does not let role `{from}` start role `{role}`"
                )
            }
            Self::NotItsStarter { participant } => write!(
                f,
                "participant {} is not a worker you started; only the Human and whoever started \
                 a worker may stop it or start it again",
                participant.get()
            ),
            Self::RoleFull { role, max } => write!(
                f,
                "role `{role}` has its {max} participant(s) already, as many as the score allows"
            ),
            Self::TeamFull { max } => write!(
                f,
                "the team has {max} participants already, as many as the score allows"
            ),
            Self::KindReserved {
                kind,
                work_rules: true,
            } if *kind != MailKind::Alert => write!(
                f,
                "in a team with work rules, mail of kind `{kind}` comes only from the work tools; \
                 use `{}` instead, or the kind `note` or `ask`",
                work_tool(*kind)
            ),
            Self::KindReserved { kind, .. } => write!(
                f,
                "mail of kind `{kind}` is written only by Descant; use the kind `note` or `ask`"
            ),
            Self::UnknownMail(id) => write!(
                f,
                "mail {id} is not one you sent or received in this team; reply_to names such a \
                 mail"
            ),
            Self::ClientIdReused { client_id, first } => write!(
                f,
                "client id `{client_id}` was used for mail {} with another recipient or text; \
                 give this mail a new one",
                first.get()
            ),
            Self::NotHeld(participant) => write!(
                f,
                "worker {} is not held; only a worker held after failed turns is retried",
                participant.get()
            ),
            Self::RetriesExhausted {
                participant,
                retries,
            } => write!(
                f,
                "worker {} was retried {retries} times since its last completed turn; only the \
                 Human may retry it again",
                participant.get()
            ),
        }
    }
}

impl Refusal {
    /// The words for the team's record. They name only what the store or the score holds
    /// (roles, ids, limits), never what the caller wrote, which could be anything, its
    /// credential or a mail's text included.
    #[must_use]
    pub fn for_record(&self) -> String {
        match self {
            Self::NotRegistered
            | Self::HumanOnly(_)
            | Self::SessionOnly
            | Self::RouteNotAllowed { .. }
            | Self::StartNotAllowed { .. }
            | Self::NotItsStarter { .. }
            | Self::AmbiguousRecipient { .. }
            | Self::RoleFull { .. }
            | Self::TeamFull { .. }
            | Self::InNoTeam
            | Self::KindReserved { .. }
            | Self::UnknownMail(_)
            | Self::NotHeld(_)
            | Self::RetriesExhausted { .. }
            | Self::Replaced(_) => self.to_string(),
            Self::NotAMember(_) => "the call named a team the caller is not in".into(),
            Self::TeamClosed(_) => "the call named a closed team".into(),
            Self::TeamNeeded(_) => "the call named no team, and the caller is in several".into(),
            Self::UnknownRecipient(_) => {
                "no participant or role of the team matched the recipient".into()
            }
            Self::UnknownRole(_) => "the call named a role the team's score does not have".into(),
            Self::ClientIdReused { first, .. } => format!(
                "the client id of mail {} was used again for another mail",
                first.get()
            ),
        }
    }
}

/// Decides a method of the daemon itself: the Human's alone, except that an attended session,
/// which is the Human, founds a team (FEAT-003 design, "Attending").
///
/// # Errors
///
/// [`Refusal::HumanOnly`] for a worker, and for a session asking anything but founding.
pub fn authorize_daemon(principal: &Principal, action: DaemonAction) -> Result<(), Refusal> {
    match (principal, action) {
        (Principal::Human, _) | (Principal::Session { .. }, DaemonAction::FoundTeam) => Ok(()),
        (
            Principal::Session { .. },
            DaemonAction::Inspect | DaemonAction::Stop | DaemonAction::CloseTeam,
        )
        | (Principal::Worker(_), _) => Err(Refusal::HumanOnly(action)),
    }
}

/// Decides a method of an attended session about itself: the session's alone.
///
/// # Errors
///
/// [`Refusal::SessionOnly`] for the Human and for a worker.
pub fn authorize_session(principal: &Principal) -> Result<SessionId, Refusal> {
    match principal {
        Principal::Session { session, .. } => Ok(*session),
        Principal::Human | Principal::Worker(_) => Err(Refusal::SessionOnly),
    }
}

/// The team a call acts in, among the caller's open ones: the one it names, or its only one. A
/// worker has exactly one, so its calls need not name it. A closed team takes no call.
///
/// # Errors
///
/// [`Refusal::NotAMember`] when the named team is not one of `mine`, [`Refusal::TeamClosed`]
/// when it is closed; [`Refusal::InNoTeam`] or [`Refusal::TeamNeeded`] when no team is named and
/// the caller is in no open team or in several.
pub fn choose_team<'m>(
    named: Option<&str>,
    mine: &'m [Membership],
) -> Result<&'m Membership, Refusal> {
    if let Some(name) = named {
        return match mine.iter().find(|m| m.name == name) {
            None => Err(Refusal::NotAMember(name.to_owned())),
            Some(m) if m.closed => Err(Refusal::TeamClosed(name.to_owned())),
            Some(m) => Ok(m),
        };
    }
    let open: Vec<&Membership> = mine.iter().filter(|m| !m.closed).collect();
    match open.as_slice() {
        [] => Err(Refusal::InNoTeam),
        [only] => Ok(only),
        several => Err(Refusal::TeamNeeded(
            several.iter().map(|m| m.name.clone()).collect(),
        )),
    }
}

/// Decides a call within a team, by `actor`, one of `members`, under the team's `score`.
///
/// A recipient that is a role name is judged by the route first and then resolved to that
/// role's one participant, so a route the score forbids is refused as such even before anyone
/// holds the role. A recipient that is a participant id is resolved first, and judged by its
/// role.
///
/// # Errors
///
/// The [`Refusal`] that applies.
///
/// # Panics
///
/// If `actor` is not one of `members`: the shell resolved the caller from the same facts.
pub fn authorize(
    score: &Score,
    members: &[Member],
    actor: ParticipantId,
    action: TeamAction<'_>,
) -> Result<Allowed, Refusal> {
    let me = members
        .iter()
        .find(|m| m.id == actor)
        .expect("the actor is a member of its team");
    match action {
        TeamAction::Send { to, kind } => send(score, members, me, to, kind).map(Allowed::Send),
        TeamAction::Start { role } => start(score, members, me, role).map(Allowed::Start),
        TeamAction::StartAgain { participant } => {
            started_by_me(members, me, participant).map(Allowed::StartAgain)
        }
        TeamAction::Stop { participant } => {
            started_by_me(members, me, participant).map(Allowed::Stop)
        }
        TeamAction::Retry { participant } => retry(members, me, participant).map(Allowed::Retry),
        TeamAction::Describe => Ok(Allowed::Describe(reach(score, members, me))),
        TeamAction::CreateAssignment => Ok(Allowed::CreateAssignment),
        TeamAction::Dispatch { to } => recipient(score, members, to).map(Allowed::Dispatch),
        TeamAction::Assignments => Ok(Allowed::Assignments),
        TeamAction::OnAssignment(act) => Ok(Allowed::OnAssignment(act)),
    }
}

/// What `me` may reach: every member of a role it may message (itself excluded), and the
/// score's roles it may message or start, in the score's order.
fn reach(score: &Score, members: &[Member], me: &Member) -> Reach {
    let roles = |allowed: &dyn Fn(&RoleName) -> bool| -> Vec<RoleName> {
        score
            .roles()
            .keys()
            .filter(|r| allowed(r))
            .cloned()
            .collect()
    };
    Reach {
        role: me.role.clone(),
        participants: members
            .iter()
            .filter(|m| m.id != me.id && score.may_message(&me.role, &m.role))
            .map(|m| (m.id, m.role.clone()))
            .collect(),
        may_message: roles(&|r| score.may_message(&me.role, r)),
        may_start: roles(&|r| score.may_start(&me.role, r)),
    }
}

/// The worker `participant`, if `me` may stop it or start it again: the Human may, for any
/// worker of its team, and so may the participant that started it.
fn started_by_me(
    members: &[Member],
    me: &Member,
    participant: u64,
) -> Result<ParticipantId, Refusal> {
    let worker = members
        .iter()
        .find(|m| m.id.get() == participant)
        .ok_or_else(|| Refusal::UnknownRecipient(participant.to_string()))?;
    let mine = match me.kind {
        ParticipantKind::Human => worker.kind == ParticipantKind::Worker,
        ParticipantKind::Worker => worker.started_by == Some(me.id),
    };
    if mine {
        Ok(worker.id)
    } else {
        Err(Refusal::NotItsStarter {
            participant: worker.id,
        })
    }
}

/// The held worker `participant`, if `me` may retry it: the Human always, its starter until
/// [`MAX_RETRIES`] retries without a completed turn (CHG-001, decision 5).
fn retry(members: &[Member], me: &Member, participant: u64) -> Result<ParticipantId, Refusal> {
    let id = started_by_me(members, me, participant)?;
    let worker = members
        .iter()
        .find(|m| m.id == id)
        .expect("started_by_me found it among the members");
    if !worker.held {
        return Err(Refusal::NotHeld(id));
    }
    if me.kind == ParticipantKind::Worker && worker.retries >= MAX_RETRIES {
        return Err(Refusal::RetriesExhausted {
            participant: id,
            retries: worker.retries,
        });
    }
    Ok(id)
}

fn send(
    score: &Score,
    members: &[Member],
    me: &Member,
    to: &str,
    kind: Option<MailKind>,
) -> Result<ParticipantId, Refusal> {
    let work_rules = score.has_work_rules();
    if let Some(kind) = kind.filter(|kind| !kind.sendable(work_rules)) {
        return Err(Refusal::KindReserved { kind, work_rules });
    }
    let route = |role: &RoleName| {
        if score.may_message(&me.role, role) {
            Ok(())
        } else {
            Err(Refusal::RouteNotAllowed {
                from: me.role.clone(),
                to: role.clone(),
            })
        }
    };
    match named(score, members, to)? {
        Named::Participant(recipient) => {
            route(&recipient.role)?;
            Ok(recipient.id)
        }
        Named::Role(role) => {
            route(&role)?;
            holder(members, role, to)
        }
    }
}

/// What a recipient's text names: a participant by its id, or a role of the score.
enum Named<'m> {
    Participant(&'m Member),
    Role(RoleName),
}

fn named<'m>(score: &Score, members: &'m [Member], to: &str) -> Result<Named<'m>, Refusal> {
    let unknown = || Refusal::UnknownRecipient(to.to_owned());
    if let Ok(id) = to.parse::<u64>() {
        return members
            .iter()
            .find(|m| m.id.get() == id)
            .map(Named::Participant)
            .ok_or_else(unknown);
    }
    RoleName::new(to)
        .filter(|role| score.role(role).is_some())
        .map(Named::Role)
        .ok_or_else(unknown)
}

/// The one participant holding `role`.
fn holder(members: &[Member], role: RoleName, to: &str) -> Result<ParticipantId, Refusal> {
    let holders: Vec<&Member> = members.iter().filter(|m| m.role == role).collect();
    match holders.as_slice() {
        [] => Err(Refusal::UnknownRecipient(to.to_owned())),
        [one] => Ok(one.id),
        several => Err(Refusal::AmbiguousRecipient {
            role,
            holders: several.iter().map(|m| m.id).collect(),
        }),
    }
}

/// The participant `to` names, by id or by a role one participant holds, whatever the routes:
/// an assignee is reached by the work rights.
fn recipient(score: &Score, members: &[Member], to: &str) -> Result<ParticipantId, Refusal> {
    match named(score, members, to)? {
        Named::Participant(member) => Ok(member.id),
        Named::Role(role) => holder(members, role, to),
    }
}

fn start(score: &Score, members: &[Member], me: &Member, role: &str) -> Result<RoleName, Refusal> {
    let (name, declared) = RoleName::new(role)
        .and_then(|name| score.role(&name).map(|r| (name, r)))
        .ok_or_else(|| Refusal::UnknownRole(role.to_owned()))?;
    if !score.may_start(&me.role, &name) {
        return Err(Refusal::StartNotAllowed {
            from: me.role.clone(),
            role: name,
        });
    }
    let holding = members.iter().filter(|m| m.role == name).count();
    if u32::try_from(holding).unwrap_or(u32::MAX) >= declared.max_instances {
        return Err(Refusal::RoleFull {
            max: declared.max_instances,
            role: name,
        });
    }
    if u32::try_from(members.len()).unwrap_or(u32::MAX) >= score.max_participants() {
        return Err(Refusal::TeamFull {
            max: score.max_participants(),
        });
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::score::{Limits, Role};

    fn name(s: &str) -> RoleName {
        RoleName::new(s).unwrap()
    }

    /// lead ↔ peer, peer ↔ peer; lead starts peer (at most 2); a team of at most 3.
    fn score() -> Score {
        let set = |names: &[&str]| names.iter().map(|n| name(n)).collect::<BTreeSet<_>>();
        let roles = BTreeMap::from([
            (
                name("lead"),
                Role {
                    may_message: set(&["peer"]),
                    may_start: set(&["peer"]),
                    ..Role::default()
                },
            ),
            (
                name("peer"),
                Role {
                    may_message: set(&["lead", "peer"]),
                    max_instances: 2,
                    ..Role::default()
                },
            ),
        ]);
        Score::new(
            name("lead"),
            Limits {
                max_participants: 3,
                max_writers: None,
            },
            roles,
        )
        .unwrap()
    }

    fn member(id: u64, role: &str, kind: ParticipantKind) -> Member {
        Member {
            id: ParticipantId::new(id),
            role: name(role),
            kind,
            // Workers here are started by the Human, participant 1.
            started_by: (kind == ParticipantKind::Worker).then(|| ParticipantId::new(1)),
            held: false,
            retries: 0,
        }
    }

    fn human() -> Member {
        member(1, "lead", ParticipantKind::Human)
    }

    fn peer(id: u64) -> Member {
        member(id, "peer", ParticipantKind::Worker)
    }

    fn send(members: &[Member], actor: u64, to: &str) -> Result<Allowed, Refusal> {
        authorize(
            &score(),
            members,
            ParticipantId::new(actor),
            TeamAction::Send { to, kind: None },
        )
    }

    /// Who may retry a worker held after failed turns of its provider (CHG-001, decision 5):
    /// the refusal of a caller that did not start it comes first, then whether it is held,
    /// then a worker starter's three retries; the Human has no limit.
    #[test]
    fn a_retry_is_its_starters_or_the_humans_and_a_workers_three_times_at_most() {
        let retry = |members: &[Member], actor: u64, participant: u64| {
            authorize(
                &score(),
                members,
                ParticipantId::new(actor),
                TeamAction::Retry { participant },
            )
        };
        let held = |id: u64, by: u64, retries: u32| Member {
            started_by: Some(ParticipantId::new(by)),
            held: true,
            retries,
            ..peer(id)
        };
        let worker = ParticipantId::new(3);
        // Peer 2 started peer 3, which is held.
        for retries in 0..MAX_RETRIES {
            let members = [human(), peer(2), held(3, 2, retries)];
            assert_eq!(retry(&members, 2, 3), Ok(Allowed::Retry(worker)));
            assert_eq!(retry(&members, 1, 3), Ok(Allowed::Retry(worker)));
        }
        let members = [human(), peer(2), held(3, 2, MAX_RETRIES)];
        assert_eq!(
            retry(&members, 2, 3),
            Err(Refusal::RetriesExhausted {
                participant: worker,
                retries: MAX_RETRIES
            })
        );
        assert_eq!(retry(&members, 1, 3), Ok(Allowed::Retry(worker)));
        // A participant that did not start it is refused as for `stop`, held or not.
        let other = Member {
            started_by: Some(ParticipantId::new(2)),
            ..peer(4)
        };
        for third in [held(3, 1, 0), peer(3)] {
            let members = [human(), peer(2), third];
            assert!(
                matches!(retry(&members, 2, 3), Err(Refusal::NotItsStarter { .. })),
                "{:?}",
                retry(&members, 2, 3)
            );
        }
        let members = [human(), peer(2), held(3, 2, 0), other];
        assert!(matches!(
            retry(&members, 4, 3),
            Err(Refusal::NotItsStarter { .. })
        ));
        // Not held: refused, whoever asks.
        let members = [
            human(),
            peer(2),
            Member {
                started_by: Some(ParticipantId::new(2)),
                ..peer(3)
            },
        ];
        assert_eq!(retry(&members, 2, 3), Err(Refusal::NotHeld(worker)));
        assert_eq!(retry(&members, 1, 3), Err(Refusal::NotHeld(worker)));
    }

    #[test]
    fn ac_022_reserved_kinds_are_refused_by_whether_the_score_has_work_rules() {
        let members = [human(), peer(2)];
        let mut roles = score().roles().clone();
        {
            use crate::score::Right;
            roles.get_mut(&name("peer")).unwrap().work = BTreeSet::from([Right::Write]);
            roles.get_mut(&name("lead")).unwrap().work =
                BTreeSet::from([Right::Create, Right::Dispatch, Right::Answer, Right::Decide]);
        }
        let limits = Limits {
            max_participants: 3,
            max_writers: None,
        };
        let with_rules = Score::new(name("lead"), limits, roles).unwrap();
        for (rules, work_rules) in [(score(), false), (with_rules, true)] {
            for kind in MailKind::ALL {
                let sent = authorize(
                    &rules,
                    &members,
                    ParticipantId::new(1),
                    TeamAction::Send {
                        to: "2",
                        kind: Some(kind),
                    },
                );
                let reserved = kind == MailKind::Alert
                    || (work_rules
                        && matches!(kind, MailKind::Task | MailKind::Handback | MailKind::Rework));
                if reserved {
                    assert_eq!(
                        sent,
                        Err(Refusal::KindReserved { kind, work_rules }),
                        "{kind} with work rules {work_rules}"
                    );
                } else {
                    assert!(
                        sent.is_ok(),
                        "{kind} with work rules {work_rules}: {sent:?}"
                    );
                }
            }
        }
        let task = Refusal::KindReserved {
            kind: MailKind::Task,
            work_rules: true,
        };
        assert!(task.to_string().contains("`dispatch`"), "{task}");
        let alert = Refusal::KindReserved {
            kind: MailKind::Alert,
            work_rules: false,
        };
        assert!(alert.to_string().contains("only by Descant"), "{alert}");
    }

    fn start(members: &[Member], actor: u64, role: &str) -> Result<Allowed, Refusal> {
        authorize(
            &score(),
            members,
            ParticipantId::new(actor),
            TeamAction::Start { role },
        )
    }

    #[test]
    fn a_participant_reaches_whom_its_role_may_message_or_start() {
        let team = [human(), peer(2), peer(3)];
        let describe = |actor| match authorize(
            &score(),
            &team,
            ParticipantId::new(actor),
            TeamAction::Describe,
        ) {
            Ok(Allowed::Describe(reach)) => reach,
            other => panic!("{other:?}"),
        };
        let of = |ids: &[(u64, &str)]| -> Vec<(ParticipantId, RoleName)> {
            ids.iter()
                .map(|(id, role)| (ParticipantId::new(*id), name(role)))
                .collect()
        };
        assert_eq!(
            describe(2),
            Reach {
                role: name("peer"),
                participants: of(&[(1, "lead"), (3, "peer")]),
                may_message: vec![name("lead"), name("peer")],
                may_start: vec![],
            }
        );
        assert_eq!(
            describe(1),
            Reach {
                role: name("lead"),
                participants: of(&[(2, "peer"), (3, "peer")]),
                may_message: vec![name("peer")],
                may_start: vec![name("peer")],
            }
        );
    }

    #[test]
    fn a_role_name_resolves_to_its_one_holder() {
        let team = [human(), peer(2)];
        assert_eq!(
            send(&team, 1, "peer"),
            Ok(Allowed::Send(ParticipantId::new(2)))
        );
        assert_eq!(
            send(&team, 2, "1"),
            Ok(Allowed::Send(ParticipantId::new(1)))
        );
    }

    #[test]
    fn a_route_the_score_forbids_is_refused_before_anyone_holds_the_role() {
        // lead may not message lead; nobody else holds it, and the route decides.
        assert_eq!(
            send(&[human()], 1, "lead"),
            Err(Refusal::RouteNotAllowed {
                from: name("lead"),
                to: name("lead")
            })
        );
        // The same route by participant id.
        assert_eq!(
            send(&[human()], 1, "1"),
            Err(Refusal::RouteNotAllowed {
                from: name("lead"),
                to: name("lead")
            })
        );
    }

    #[test]
    fn a_recipient_that_is_not_there_is_unknown() {
        let team = [human()];
        for to in ["peer", "ghost", "Peer", "7", ""] {
            assert_eq!(
                send(&team, 1, to),
                Err(Refusal::UnknownRecipient(to.to_owned())),
                "{to}"
            );
        }
    }

    /// An assignee is named as a recipient is, by id or by a role one participant holds, but
    /// whatever the routes: notices follow the work rights (FEAT-004). The work methods are
    /// allowed to any member here; `assignment` decides their rights.
    #[test]
    fn an_assignee_is_named_as_a_recipient_whatever_the_routes() {
        let team = [human(), peer(2), peer(3)];
        let dispatch = |actor: u64, to: &str| {
            authorize(
                &score(),
                &team,
                ParticipantId::new(actor),
                TeamAction::Dispatch { to },
            )
        };
        // No route is checked: the lead names itself, which the score does not let it message.
        assert_eq!(
            dispatch(2, "1"),
            Ok(Allowed::Dispatch(ParticipantId::new(1)))
        );
        assert_eq!(
            dispatch(1, "lead"),
            Ok(Allowed::Dispatch(ParticipantId::new(1)))
        );
        assert_eq!(
            dispatch(1, "peer"),
            Err(Refusal::AmbiguousRecipient {
                role: name("peer"),
                holders: vec![ParticipantId::new(2), ParticipantId::new(3)]
            })
        );
        assert_eq!(
            dispatch(1, "9"),
            Err(Refusal::UnknownRecipient("9".to_owned()))
        );
        for action in [TeamAction::CreateAssignment, TeamAction::Assignments] {
            let allowed = authorize(&score(), &team, ParticipantId::new(2), action);
            assert!(
                matches!(
                    allowed,
                    Ok(Allowed::CreateAssignment | Allowed::Assignments)
                ),
                "{allowed:?}"
            );
        }
        // An act on one assignment is decided by `assignment`, which reads it.
        let act = crate::assignment::Act::HandBack;
        assert_eq!(
            authorize(
                &score(),
                &team,
                ParticipantId::new(2),
                TeamAction::OnAssignment(act)
            ),
            Ok(Allowed::OnAssignment(act))
        );
    }

    #[test]
    fn a_role_held_by_several_is_ambiguous() {
        let team = [human(), peer(2), peer(3)];
        assert_eq!(
            send(&team, 1, "peer"),
            Err(Refusal::AmbiguousRecipient {
                role: name("peer"),
                holders: vec![ParticipantId::new(2), ParticipantId::new(3)]
            })
        );
        assert_eq!(
            send(&team, 2, "3"),
            Ok(Allowed::Send(ParticipantId::new(3)))
        );
    }

    #[test]
    fn starts_follow_the_score_and_its_limits() {
        assert_eq!(
            start(&[human()], 1, "peer"),
            Ok(Allowed::Start(name("peer")))
        );
        assert_eq!(
            start(&[human(), peer(2)], 2, "peer"),
            Err(Refusal::StartNotAllowed {
                from: name("peer"),
                role: name("peer")
            })
        );
        assert_eq!(
            start(&[human()], 1, "ghost"),
            Err(Refusal::UnknownRole("ghost".into()))
        );
        // The founder's role is full with the Human in it.
        assert_eq!(
            start(&[human()], 1, "lead"),
            Err(Refusal::StartNotAllowed {
                from: name("lead"),
                role: name("lead")
            })
        );
        assert_eq!(
            start(&[human(), peer(2), peer(3)], 1, "peer"),
            Err(Refusal::RoleFull {
                role: name("peer"),
                max: 2
            })
        );
    }

    #[test]
    fn the_team_limit_counts_every_participant() {
        let mut roles = score().roles().clone();
        roles.get_mut(&name("peer")).unwrap().max_instances = 5;
        let score = Score::new(
            name("lead"),
            Limits {
                max_participants: 3,
                max_writers: None,
            },
            roles,
        )
        .unwrap();
        let start = |members: &[Member]| {
            authorize(
                &score,
                members,
                ParticipantId::new(1),
                TeamAction::Start { role: "peer" },
            )
        };
        assert!(start(&[human(), peer(2)]).is_ok());
        assert_eq!(
            start(&[human(), peer(2), peer(3)]),
            Err(Refusal::TeamFull { max: 3 })
        );
    }

    #[test]
    fn the_record_names_nothing_the_caller_wrote() {
        let secret = "0123456789abcdef the plan";
        for refusal in [
            Refusal::NotAMember(secret.into()),
            Refusal::TeamNeeded(vec![secret.into()]),
            Refusal::UnknownRecipient(secret.into()),
            Refusal::UnknownRole(secret.into()),
            Refusal::ClientIdReused {
                client_id: secret.into(),
                first: MailId::new(1),
            },
        ] {
            assert!(refusal.to_string().contains(secret), "{refusal:?}");
            assert!(!refusal.for_record().contains(secret), "{refusal:?}");
        }
    }

    #[test]
    fn daemon_methods_are_the_humans() {
        for action in [
            DaemonAction::Inspect,
            DaemonAction::Stop,
            DaemonAction::FoundTeam,
            DaemonAction::CloseTeam,
        ] {
            let worker = Principal::Worker(Membership {
                team: TeamId::new(1),
                name: "t".into(),
                participant: ParticipantId::new(2),
                closed: false,
            });
            assert_eq!(authorize_daemon(&Principal::Human, action), Ok(()));
            assert_eq!(
                authorize_daemon(&worker, action),
                Err(Refusal::HumanOnly(action))
            );
        }
    }

    #[test]
    fn a_team_is_the_named_one_or_the_only_one() {
        let team = |id: u64, name: &str| Membership {
            team: TeamId::new(id),
            name: name.into(),
            participant: ParticipantId::new(id * 10),
            closed: false,
        };
        let one = [team(1, "a")];
        let two = [team(1, "a"), team(2, "b")];
        assert_eq!(choose_team(None, &one), Ok(&one[0]));
        assert_eq!(choose_team(Some("b"), &two), Ok(&two[1]));
        assert_eq!(choose_team(None, &[]), Err(Refusal::InNoTeam));
        assert_eq!(
            choose_team(None, &two),
            Err(Refusal::TeamNeeded(vec!["a".into(), "b".into()]))
        );
        assert_eq!(
            choose_team(Some("c"), &two),
            Err(Refusal::NotAMember("c".into()))
        );
    }

    #[test]
    fn a_closed_team_takes_no_call_and_is_not_chosen_for_one() {
        let team = |id: u64, name: &str, closed: bool| Membership {
            team: TeamId::new(id),
            name: name.into(),
            participant: ParticipantId::new(id * 10),
            closed,
        };
        let mine = [team(1, "a", true), team(2, "b", false)];
        assert_eq!(
            choose_team(Some("a"), &mine),
            Err(Refusal::TeamClosed("a".into()))
        );
        assert_eq!(choose_team(None, &mine), Ok(&mine[1]));
        assert_eq!(choose_team(None, &mine[..1]), Err(Refusal::InNoTeam));
        let three = [team(1, "a", true), team(2, "b", false), team(3, "c", false)];
        assert_eq!(
            choose_team(None, &three),
            Err(Refusal::TeamNeeded(vec!["b".into(), "c".into()]))
        );
    }

    #[test]
    fn the_human_and_a_workers_starter_may_stop_it_or_start_it_again() {
        let mut started = peer(3);
        started.started_by = Some(ParticipantId::new(2));
        let members = [human(), peer(2), started];
        let decide =
            |actor: u64, action| authorize(&score(), &members, ParticipantId::new(actor), action);
        for action in [
            TeamAction::Stop { participant: 3 },
            TeamAction::StartAgain { participant: 3 },
        ] {
            let allowed = if matches!(action, TeamAction::Stop { .. }) {
                Allowed::Stop(ParticipantId::new(3))
            } else {
                Allowed::StartAgain(ParticipantId::new(3))
            };
            // The Human, and peer 2, which started it.
            assert_eq!(decide(1, action), Ok(allowed.clone()));
            assert_eq!(decide(2, action), Ok(allowed));
            // Not the worker itself, nor anyone else.
            assert_eq!(
                decide(3, action),
                Err(Refusal::NotItsStarter {
                    participant: ParticipantId::new(3)
                })
            );
        }
        // The Human is no worker to stop; a worker no one has is unknown.
        assert_eq!(
            decide(2, TeamAction::Stop { participant: 1 }),
            Err(Refusal::NotItsStarter {
                participant: ParticipantId::new(1)
            })
        );
        assert_eq!(
            decide(1, TeamAction::Stop { participant: 1 }),
            Err(Refusal::NotItsStarter {
                participant: ParticipantId::new(1)
            })
        );
        assert_eq!(
            decide(1, TeamAction::Stop { participant: 9 }),
            Err(Refusal::UnknownRecipient("9".into()))
        );
    }
}
