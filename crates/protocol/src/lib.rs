//! The control channel (D-004): JSON-RPC 2.0, one JSON object per line, over a per-user Unix
//! socket. These types are the source of the committed schema `schema/control.schema.json`
//! (D-007); `tests/schema.rs` fails when the two differ.
//!
//! A connection opens with [`Call::Hello`], which carries the client's [`PROTOCOL_VERSION`];
//! Phase 1 requires an exact match. Every later call carries a participant [`Credential`] in
//! its params ([`Authenticated`]); one without is refused as [`Refusal::NotRegistered`]. Each
//! method maps to the `domain` [`Action`] it asks for in one exhaustive match
//! ([`Call::action`]), so a method cannot be added without an authorization decision (proposed
//! invariant 3). A refused call is a JSON-RPC error whose `data.refusal` is a stable [`Refusal`]
//! code; a line the daemon cannot serve is a plain JSON-RPC fault ([`rpc_error`]).
//!
//! A catch-all `_` arm over an enum is refused here, so that no match, [`Call::action`] above
//! all, can take in a new method without a decision.
#![deny(clippy::wildcard_enum_match_arm)]

mod paths;
pub mod schema;
mod secret;
pub mod tools;

use descant_domain::authorize::{self, Action, DaemonAction, TeamAction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use paths::{MustExist, StateDir, StateDirError, UnsafeState, config_file};
pub use secret::{Credential, MailText};

/// The protocol version this build speaks. Client and daemon must be equal in Phase 1.
pub const PROTOCOL_VERSION: u32 = 1;

/// The JSON-RPC error code of every refusal; the reason is in `data.refusal`.
pub const REFUSAL_CODE: i64 = -32000;

/// The `"jsonrpc": "2.0"` member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum JsonRpc {
    /// JSON-RPC 2.0.
    #[serde(rename = "2.0")]
    V2,
}

/// One request line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Request {
    /// Always `"2.0"`.
    pub jsonrpc: JsonRpc,
    /// Chosen by the client; the response carries it back.
    pub id: u64,
    /// The method and its params.
    #[serde(flatten)]
    pub call: Call,
}

/// Every method of the control channel, with its params. The daemon matches this enum
/// exhaustively, so a new method cannot be added without a decision on how it is served.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
pub enum Call {
    /// Opens a connection. Answered with [`HelloResult`].
    #[serde(rename = "hello")]
    Hello(Hello),
    /// The daemon's state. The Human only. Answered with [`DaemonStatus`].
    #[serde(rename = "daemon.status")]
    DaemonStatus(Authenticated<NoArgs>),
    /// Stops the daemon. The Human only. Answered with [`Stopping`].
    #[serde(rename = "daemon.stop")]
    DaemonStop(Authenticated<NoArgs>),
    /// The health of the daemon, each team and each agent, each problem with its fix. The
    /// Human only. Answered with [`Health`].
    #[serde(rename = "health")]
    Health(Authenticated<NoArgs>),
    /// Founds a team from a score; the Human takes the founder's role. The Human only.
    /// Answered with [`FoundResult`].
    #[serde(rename = "team.found")]
    TeamFound(Authenticated<FoundArgs>),
    /// Sends a mail, as the score allows. Answered with [`SendResult`].
    #[serde(rename = "send")]
    Send(Authenticated<SendArgs>),
    /// Starts a worker for a role, as the score allows, or starts a stopped worker again.
    /// Answered with [`StartResult`].
    #[serde(rename = "start")]
    Start(Authenticated<StartArgs>),
    /// Stops a worker: the Human, or the participant that started it. Answered with
    /// [`StopResult`].
    #[serde(rename = "stop")]
    Stop(Authenticated<StopArgs>),
    /// The caller's team: its role, and whom it may message or start. Any participant.
    /// Answered with [`TeamDescription`].
    #[serde(rename = "team.describe")]
    TeamDescribe(Authenticated<TeamArgs>),
    /// The mail sent to the Human in every team, which stays pending: reading it changes
    /// nothing. The Human only. Answered with [`Inbox`].
    #[serde(rename = "inbox")]
    Inbox(Authenticated<NoArgs>),
}

impl Call {
    /// The method name on the wire.
    #[must_use]
    pub fn method(&self) -> &'static str {
        match self {
            Self::Hello(_) => "hello",
            Self::DaemonStatus(_) => "daemon.status",
            Self::DaemonStop(_) => "daemon.stop",
            Self::Health(_) => "health",
            Self::TeamFound(_) => "team.found",
            Self::Send(_) => "send",
            Self::Start(_) => "start",
            Self::Stop(_) => "stop",
            Self::TeamDescribe(_) => "team.describe",
            Self::Inbox(_) => "inbox",
        }
    }

    /// What the call asks for, for `domain::authorize`.
    #[must_use]
    pub fn action(&self) -> Action<'_> {
        match self {
            Self::Hello(_) => Action::Open,
            Self::DaemonStatus(_) | Self::Health(_) | Self::Inbox(_) => {
                Action::Daemon(DaemonAction::Inspect)
            }
            Self::DaemonStop(_) => Action::Daemon(DaemonAction::Stop),
            Self::TeamFound(_) => Action::Daemon(DaemonAction::FoundTeam),
            Self::Send(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: TeamAction::Send { to: &call.args.to },
            },
            Self::Start(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: match (call.args.participant, &call.args.role) {
                    (Some(participant), _) => TeamAction::StartAgain { participant },
                    (None, role) => TeamAction::Start {
                        role: role.as_deref().unwrap_or_default(),
                    },
                },
            },
            Self::Stop(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: TeamAction::Stop {
                    participant: call.args.participant,
                },
            },
            Self::TeamDescribe(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: TeamAction::Describe,
            },
        }
    }

    /// The caller's credential; `None` for `hello` and for a call that carries none.
    #[must_use]
    pub fn credential(&self) -> Option<&Credential> {
        match self {
            Self::Hello(_) => None,
            Self::DaemonStatus(call)
            | Self::DaemonStop(call)
            | Self::Health(call)
            | Self::Inbox(call) => call.credential.as_ref(),
            Self::TeamFound(call) => call.credential.as_ref(),
            Self::Send(call) => call.credential.as_ref(),
            Self::Start(call) => call.credential.as_ref(),
            Self::Stop(call) => call.credential.as_ref(),
            Self::TeamDescribe(call) => call.credential.as_ref(),
        }
    }
}

/// The params of `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Hello {
    /// The client's [`PROTOCOL_VERSION`].
    pub protocol: u32,
    /// What the client is, for the daemon's record, such as `descant 0.1.0 (cli)`.
    pub client: String,
}

/// Params that carry the caller's credential, besides the method's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "Authenticated_{T}")]
pub struct Authenticated<T> {
    /// The caller's credential, read from its credential file. A call without one is refused
    /// as [`Refusal::NotRegistered`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<Credential>,
    /// The method's own params.
    #[serde(flatten)]
    pub args: T,
}

/// A method with no params of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct NoArgs {}

/// The params of `send`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SendArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The recipient: a participant id or a role name.
    pub to: String,
    /// The sender's identifier for this mail, so that sending it again records it once.
    pub client_id: String,
    /// The mail's text.
    pub body: MailText,
}

/// The params of `team.found`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FoundArgs {
    /// The score's name, such as `slp` or a file's name without `.toml`.
    pub score: String,
    /// The score itself, as TOML; the team is decided by it from now on.
    pub score_text: String,
    /// The directory the team's workers run in: an absolute path, the caller's working
    /// directory.
    pub directory: String,
    /// The team's name; the score's name when left out, with `-2`, `-3`... if that is taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The params of `start`: a role to start a new worker for, or a stopped worker to start
/// again; exactly one of the two.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The role to start a new worker for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The stopped worker to start again, with its id, role and pending mail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participant: Option<u64>,
}

/// The params of `stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StopArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The worker to stop.
    pub participant: u64,
}

/// The params of `team.describe`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct TeamArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

/// The result of `team.describe`: what the caller may reach under the team's score. A start
/// may still be refused when a limit is reached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TeamDescription {
    /// The team's name.
    pub team: String,
    /// The caller's participant id.
    pub participant: u64,
    /// The caller's role.
    pub role: String,
    /// The participants the caller may message, in the order they joined.
    pub may_message: Vec<Reachable>,
    /// The roles the caller may message; a role name is a recipient while one participant
    /// holds it.
    pub may_message_roles: Vec<String>,
    /// The roles the caller may start a worker for.
    pub may_start: Vec<String>,
}

/// A participant in [`TeamDescription`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Reachable {
    /// Its participant id.
    pub participant: u64,
    /// Its role.
    pub role: String,
}

/// The result of `inbox`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Inbox {
    /// The Human's mail, oldest first.
    pub mails: Vec<InboxMail>,
}

/// One mail to the Human in [`Inbox`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboxMail {
    /// The team it was sent in.
    pub team: String,
    /// The mail's id.
    pub mail: u64,
    /// The sender's participant id.
    pub from: u64,
    /// The sender's role.
    pub from_role: String,
    /// The mail's text.
    pub body: MailText,
}

/// The result of `stop`: the worker's process has ended, and its open turn with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct StopResult {}

/// The result of `team.found`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FoundResult {
    /// The team's name.
    pub team: String,
    /// The Human's participant id in it.
    pub participant: u64,
    /// The role the Human takes: the score's founder.
    pub role: String,
}

/// The result of `start`: the worker's process has started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartResult {
    /// The worker's participant id: new, or the one started again.
    pub participant: u64,
    /// What the Human should know of this start, such as an agent's version this Descant was
    /// not tested with (REQ-041); absent when there is nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// The result of `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HelloResult {
    /// The daemon's [`PROTOCOL_VERSION`], equal to the client's.
    pub protocol: u32,
    /// The daemon's own version.
    pub daemon: String,
}

/// The result of `daemon.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DaemonStatus {
    /// The daemon's process id.
    pub pid: u32,
    /// The daemon's own version.
    pub daemon: String,
    /// The daemon's [`PROTOCOL_VERSION`].
    pub protocol: u32,
    /// Every team the store holds.
    pub teams: Vec<TeamSummary>,
}

/// One team in [`DaemonStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TeamSummary {
    /// The team's name.
    pub name: String,
    /// The score it was founded from.
    pub score: String,
}

/// The result of `health`. Whatever it reports as a [`Problem`] makes `descant health` exit
/// non-zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Health {
    /// The daemon's process id.
    pub pid: u32,
    /// The daemon's own version.
    pub daemon: String,
    /// The daemon's [`PROTOCOL_VERSION`].
    pub protocol: u32,
    /// Every team the store holds.
    pub teams: Vec<TeamHealth>,
    /// Every coding agent Descant can run as a worker.
    pub agents: Vec<AgentHealth>,
}

/// One team in [`Health`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TeamHealth {
    /// The team's name.
    pub name: String,
    /// The score it was founded from.
    pub score: String,
    /// What is wrong with it; absent when nothing is.
    pub problem: Option<Problem>,
}

/// One coding agent in [`Health`]: its version and how Descant stands with it (REQ-041).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentHealth {
    /// The agent's name, such as `claude-code`.
    pub agent: String,
    /// The version installed; absent when the agent is not installed or its version could
    /// not be read.
    pub version: Option<String>,
    /// How that version stands; absent when there is no version.
    pub standing: Option<AgentStanding>,
    /// What is wrong with it; absent when nothing is.
    pub problem: Option<Problem>,
}

/// How an agent's version stands with this Descant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentStanding {
    /// Among the versions this Descant was tested with.
    Tested,
    /// Not among them, and not known to break.
    Untested,
    /// Known to break Descant.
    Breaking,
}

/// Something `health` found wrong, and what to do about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    /// What is wrong.
    pub what: String,
    /// What to do about it.
    pub fix: String,
}

/// The result of `daemon.stop`: the daemon stops after answering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Stopping {}

/// The result of `send`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SendResult {
    /// The mail's id.
    pub mail: u64,
    /// The same mail was sent before with the same client identifier.
    pub repeated: bool,
}

/// One response line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Response {
    /// Always `"2.0"`.
    pub jsonrpc: JsonRpc,
    /// The request's id; `null` when the request could not be read.
    pub id: Option<u64>,
    /// The result or the error.
    #[serde(flatten)]
    pub outcome: Outcome,
}

/// A response's result or error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Outcome {
    /// The method's result; its type is named in the doc of the [`Call`] variant.
    #[serde(rename = "result")]
    Result(serde_json::Value),
    /// Why the call was refused.
    #[serde(rename = "error")]
    Error(ErrorObject),
}

/// A JSON-RPC error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorObject {
    /// [`REFUSAL_CODE`] for every refusal, else one of [`rpc_error`].
    pub code: i64,
    /// What went wrong and how to fix it, in words.
    pub message: String,
    /// The stable reason, for a refusal; absent for a JSON-RPC fault ([`rpc_error`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ErrorData>,
}

/// The `data` member of an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorData {
    /// The stable reason.
    pub refusal: Refusal,
}

/// Stable reasons a call is refused: the closed list of the FEAT-002 design ("Agent tools").
/// Agents and scripts match on these; the message is for people. Adding one is a contract
/// change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// No daemon answers on the socket. Reported by the client, never sent by a daemon.
    DaemonUnreachable,
    /// The client speaks another protocol version than the daemon.
    VersionMismatch,
    /// The credential belongs to no participant.
    NotRegistered,
    /// The call names a team the caller is not in.
    NotAMember,
    /// No participant or role of the team matches the recipient.
    UnknownRecipient,
    /// The recipient names a role that several participants hold.
    AmbiguousRecipient,
    /// The score has no such role.
    UnknownRole,
    /// The score does not let the sender message the recipient.
    RouteNotAllowed,
    /// The score does not let the caller start that role.
    StartNotAllowed,
    /// A limit of the score or of Descant is reached.
    LimitReached,
    /// The client identifier was used before for another mail.
    ClientIdReused,
}

impl Refusal {
    /// Every refusal, in the order of the design's list.
    pub const ALL: [Self; 11] = [
        Self::DaemonUnreachable,
        Self::VersionMismatch,
        Self::NotRegistered,
        Self::NotAMember,
        Self::UnknownRecipient,
        Self::AmbiguousRecipient,
        Self::UnknownRole,
        Self::RouteNotAllowed,
        Self::StartNotAllowed,
        Self::LimitReached,
        Self::ClientIdReused,
    ];

    /// The code as it appears on the wire.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::DaemonUnreachable => "daemon_unreachable",
            Self::VersionMismatch => "version_mismatch",
            Self::NotRegistered => "not_registered",
            Self::NotAMember => "not_a_member",
            Self::UnknownRecipient => "unknown_recipient",
            Self::AmbiguousRecipient => "ambiguous_recipient",
            Self::UnknownRole => "unknown_role",
            Self::RouteNotAllowed => "route_not_allowed",
            Self::StartNotAllowed => "start_not_allowed",
            Self::LimitReached => "limit_reached",
            Self::ClientIdReused => "client_id_reused",
        }
    }
}

impl From<&authorize::Refusal> for Refusal {
    fn from(refusal: &authorize::Refusal) -> Self {
        use authorize::Refusal as R;
        match refusal {
            R::NotRegistered | R::HumanOnly(_) => Self::NotRegistered,
            R::NotAMember(_) | R::InNoTeam | R::TeamNeeded(_) => Self::NotAMember,
            R::UnknownRecipient(_) => Self::UnknownRecipient,
            R::AmbiguousRecipient { .. } => Self::AmbiguousRecipient,
            R::UnknownRole(_) => Self::UnknownRole,
            R::RouteNotAllowed { .. } => Self::RouteNotAllowed,
            R::StartNotAllowed { .. } | R::NotItsStarter { .. } => Self::StartNotAllowed,
            R::RoleFull { .. } | R::TeamFull { .. } => Self::LimitReached,
            R::ClientIdReused { .. } => Self::ClientIdReused,
        }
    }
}

/// JSON-RPC's own error codes, for a line that is not a call this daemon can serve. These are
/// faults of the client, not refusals, and carry no `data`.
pub mod rpc_error {
    /// The line is not JSON.
    pub const PARSE: i64 = -32700;
    /// The line is JSON but not a request of this protocol, or comes before `hello`.
    pub const INVALID_REQUEST: i64 = -32600;
    /// The method exists in the protocol but this daemon does not serve it yet.
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// The params are not valid for the method: a score with findings, a team name that is
    /// malformed or taken.
    pub const INVALID_PARAMS: i64 = -32602;
    /// The daemon failed while serving the call.
    pub const INTERNAL: i64 = -32603;
}

impl Response {
    /// A successful response.
    ///
    /// # Panics
    ///
    /// Never for the result types of this crate, which always serialize.
    #[must_use]
    pub fn result(id: u64, result: &impl Serialize) -> Self {
        let value = serde_json::to_value(result).expect("protocol results serialize");
        Self {
            jsonrpc: JsonRpc::V2,
            id: Some(id),
            outcome: Outcome::Result(value),
        }
    }

    /// A refusal.
    #[must_use]
    pub fn refused(id: Option<u64>, refusal: Refusal, message: impl Into<String>) -> Self {
        let error = ErrorObject {
            code: REFUSAL_CODE,
            message: message.into(),
            data: Some(ErrorData { refusal }),
        };
        Self {
            jsonrpc: JsonRpc::V2,
            id,
            outcome: Outcome::Error(error),
        }
    }

    /// A JSON-RPC fault: `code` is one of [`rpc_error`].
    #[must_use]
    pub fn fault(id: Option<u64>, code: i64, message: impl Into<String>) -> Self {
        let error = ErrorObject {
            code,
            message: message.into(),
            data: None,
        };
        Self {
            jsonrpc: JsonRpc::V2,
            id,
            outcome: Outcome::Error(error),
        }
    }
}
