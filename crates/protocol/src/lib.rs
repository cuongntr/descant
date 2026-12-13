//! The control channel (D-004): JSON-RPC 2.0, one JSON object per line, over a per-user Unix
//! socket. These types are the source of the committed schema `schema/control.schema.json`
//! (D-007); `tests/schema.rs` fails when the two differ.
//!
//! A connection opens with [`Call::Hello`], which carries the client's [`PROTOCOL_VERSION`];
//! Phase 1 requires an exact match. Every later call carries in its params ([`Authenticated`])
//! a participant [`Credential`] or, from an attended session's hooks, server or extension, a
//! [`SessionCaller`] (FEAT-003, D-004, D-010); one with neither, or both, is refused as
//! [`Refusal::NotRegistered`]. Each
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

use std::collections::BTreeMap;

use descant_domain::assignment::Act;
use descant_domain::authorize::{self, Action, DaemonAction, SessionAction, TeamAction};
use descant_domain::mail;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use paths::{MustExist, StateDir, StateDirError, UnsafeState, config_file};
pub use secret::{Credential, MailText};

/// The protocol version this build speaks. Client and daemon must be equal in Phase 1.
pub const PROTOCOL_VERSION: u32 = 5;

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
    /// Closes a team: stops its workers, after which it takes no call. The Human only.
    /// Answered with [`CloseResult`].
    #[serde(rename = "team.close")]
    TeamClose(Authenticated<CloseArgs>),
    /// Each open team's participants, mail not yet acknowledged, latest refusals and waiting
    /// view. The Human only. Answered with [`Status`].
    #[serde(rename = "status")]
    Status(Authenticated<NoArgs>),
    /// What `status` answers, with each open team's latest mail in every state; or, given a
    /// team and a mail, that team's mail before it. The Human only, for the terminal view.
    /// Answered with [`View`].
    #[serde(rename = "view")]
    View(Authenticated<ViewArgs>),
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
    /// Ends the hold of a worker held after failed turns of its provider, and offers its batch
    /// again, marked redelivered: the Human, or the participant that started it until its third
    /// retry without a completed turn (CHG-001). Answered with [`RetryResult`].
    #[serde(rename = "retry")]
    Retry(Authenticated<StopArgs>),
    /// The caller's team: its role, and whom it may message or start. Any participant.
    /// Answered with [`TeamDescription`].
    #[serde(rename = "team.describe")]
    TeamDescribe(Authenticated<TeamArgs>),
    /// The mail sent to the Human in every team, which stays pending: reading it changes
    /// nothing. The Human only. Answered with [`Inbox`].
    #[serde(rename = "inbox")]
    Inbox(Authenticated<NoArgs>),
    /// Registers the calling session if the daemon does not know it yet, as any call of a
    /// session does. An attended session only. Answered with [`SessionState`].
    #[serde(rename = "session.register")]
    SessionRegister(Authenticated<NoArgs>),
    /// The calling session has ended: it stops attending, and its open turn ends unfinished.
    /// An attended session only. Answered with [`SessionState`].
    #[serde(rename = "session.end")]
    SessionEnd(Authenticated<NoArgs>),
    /// The calling session attends one of the Human's open teams, taking it from the session
    /// attending it, if any. An attended session only. Answered with [`SessionState`].
    #[serde(rename = "team.attend")]
    TeamAttend(Authenticated<AttendArgs>),
    /// A turn of the calling session started: the session is busy, and when it attends a team
    /// with mail pending for the Human there, a turn is opened with that mail, bound to the
    /// agent's turn. An open turn of the session's ends unfinished first: a new turn means the
    /// one before is over. An attended session only. Answered with [`TurnStarted`].
    #[serde(rename = "session.turn_start")]
    SessionTurnStart(Authenticated<TurnStartArgs>),
    /// A turn of the calling session ended: the session is idle, and its open turn, if the end
    /// names it, is settled. An attended session only. Answered with [`TurnEnded`].
    #[serde(rename = "session.turn_end")]
    SessionTurnEnd(Authenticated<TurnEndArgs>),
    /// The calling session waits to be woken: answered once the session is idle with mail
    /// pending for the Human in the team it attends, with the wake's text, or without one when
    /// a newer waiter of the session, its next turn or its end releases this one. A session
    /// keeps one waiter. An attended session only. Answered with [`Waited`].
    #[serde(rename = "session.wait")]
    SessionWait(Authenticated<WaitArgs>),
    /// A hook or the pi extension of an attended session could not read what its agent gave it
    /// for an event: the daemon keeps the latest per agent and event, which `health` reports.
    /// Only the key is checked: a hook that cannot read its input cannot name its session. An
    /// attended session only. Answered with [`Faulted`].
    #[serde(rename = "session.fault")]
    SessionFault(Authenticated<FaultArgs>),
    /// Creates an assignment at a base commit of the team's repository, as the score's work
    /// rights allow (FEAT-004). Answered with [`AssignmentCreated`].
    #[serde(rename = "create_assignment")]
    CreateAssignment(Authenticated<CreateAssignmentArgs>),
    /// Dispatches a created assignment to a participant, who gets a notice of kind `task`, as
    /// the score's work rights allow (FEAT-004). Answered with [`Dispatched`].
    #[serde(rename = "dispatch")]
    Dispatch(Authenticated<DispatchArgs>),
    /// The team's assignments, or one with its history: every event with its actor and time.
    /// Any participant of a team with work rules (FEAT-004). Answered with [`Assignments`].
    #[serde(rename = "assignments")]
    Assignments(Authenticated<AssignmentsArgs>),
    /// Asks about a dispatched assignment: its assignee only. The dispatcher and the
    /// participants whose role may `answer` get a notice of kind `ask` (FEAT-004). Answered with
    /// [`Transitioned`].
    #[serde(rename = "ask")]
    Ask(Authenticated<AssignmentText>),
    /// Answers a question on a dispatched assignment, as the work right `answer` allows. The
    /// assignee gets a notice of kind `note`, in reply to the question's notice the answerer
    /// received (FEAT-004). Answered with [`Transitioned`].
    #[serde(rename = "answer")]
    Answer(Authenticated<AssignmentText>),
    /// Hands a dispatched assignment back: its assignee only; a read-only one with a text, a
    /// writable one with the commit its copy's branch is at, recorded as a candidate. The
    /// dispatcher and the participants whose role may `decide` get a notice of kind `handback`
    /// (FEAT-004). Answered with [`Transitioned`].
    #[serde(rename = "hand_back")]
    HandBack(Authenticated<HandBackArgs>),
    /// Queues a run of the team's verification on a handed-back assignment's latest candidate,
    /// as the work right `verify` allows. Runs go one at a time per team, in order; the
    /// caller gets the result as a notice of kind `note`, bound to the candidate's commit
    /// (FEAT-004). Answered with [`VerificationQueued`].
    #[serde(rename = "verify")]
    Verify(Authenticated<VerifyArgs>),
    /// Accepts, sends back or abandons a handed-back assignment, as the work right `decide`
    /// allows. Its assignee and dispatcher get a notice, of kind `rework` for a send back and
    /// `note` otherwise (FEAT-004). Answered with [`Transitioned`].
    #[serde(rename = "decide")]
    Decide(Authenticated<DecideArgs>),
    /// Abandons a created or dispatched assignment, with a reason: its creator, with the right
    /// `create`, or a role with `decide`. Its assignee and dispatcher get a notice of kind
    /// `note` (FEAT-004). Answered with [`Transitioned`].
    #[serde(rename = "abandon")]
    Abandon(Authenticated<AbandonArgs>),
    /// Reclaims a dispatched assignment whose assignee is a worker that has stopped, as the
    /// work right `dispatch` allows: its lease is superseded, so that the old holder's handback
    /// is refused `lease_superseded`, and it returns to created, to be dispatched again. A
    /// worker that runs, or is being started, is refused `holder_running`. Its assignee and
    /// dispatcher get a notice of kind `note` (FEAT-004). Answered with [`Transitioned`].
    #[serde(rename = "reclaim")]
    Reclaim(Authenticated<ReclaimArgs>),
    /// A verification run: its commit, its result, and where its log is, for the Human to read.
    /// The Human only (FEAT-004). Answered with [`VerificationRun`].
    #[serde(rename = "verification.log")]
    VerificationLog(Authenticated<VerificationLogArgs>),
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
            Self::TeamClose(_) => "team.close",
            Self::Status(_) => "status",
            Self::View(_) => "view",
            Self::Send(_) => "send",
            Self::Start(_) => "start",
            Self::Stop(_) => "stop",
            Self::Retry(_) => "retry",
            Self::TeamDescribe(_) => "team.describe",
            Self::Inbox(_) => "inbox",
            Self::SessionRegister(_) => "session.register",
            Self::SessionEnd(_) => "session.end",
            Self::TeamAttend(_) => "team.attend",
            Self::SessionTurnStart(_) => "session.turn_start",
            Self::SessionTurnEnd(_) => "session.turn_end",
            Self::SessionWait(_) => "session.wait",
            Self::SessionFault(_) => "session.fault",
            Self::CreateAssignment(_) => "create_assignment",
            Self::Dispatch(_) => "dispatch",
            Self::Assignments(_) => "assignments",
            Self::Ask(_) => "ask",
            Self::Answer(_) => "answer",
            Self::HandBack(_) => "hand_back",
            Self::Verify(_) => "verify",
            Self::Decide(_) => "decide",
            Self::Abandon(_) => "abandon",
            Self::Reclaim(_) => "reclaim",
            Self::VerificationLog(_) => "verification.log",
        }
    }

    /// What the call asks for, for `domain::authorize`.
    #[must_use]
    pub fn action(&self) -> Action<'_> {
        match self {
            Self::Hello(_) => Action::Open,
            Self::DaemonStatus(_)
            | Self::Health(_)
            | Self::Inbox(_)
            | Self::Status(_)
            | Self::View(_)
            | Self::VerificationLog(_) => Action::Daemon(DaemonAction::Inspect),
            Self::TeamClose(_) => Action::Daemon(DaemonAction::CloseTeam),
            Self::DaemonStop(_) => Action::Daemon(DaemonAction::Stop),
            Self::TeamFound(_) => Action::Daemon(DaemonAction::FoundTeam),
            Self::SessionRegister(_) => Action::Session(SessionAction::Register),
            Self::SessionEnd(_) => Action::Session(SessionAction::End),
            Self::SessionTurnStart(_) => Action::Session(SessionAction::TurnStart),
            Self::SessionTurnEnd(_) => Action::Session(SessionAction::TurnEnd),
            Self::SessionWait(_) => Action::Session(SessionAction::Wait),
            Self::SessionFault(_) => Action::Session(SessionAction::Fault),
            Self::TeamAttend(call) => Action::Session(SessionAction::Attend {
                team: &call.args.team,
            }),
            Self::Send(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: TeamAction::Send {
                    to: &call.args.to,
                    kind: call.args.kind.map(Into::into),
                },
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
            Self::Retry(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: TeamAction::Retry {
                    participant: call.args.participant,
                },
            },
            Self::TeamDescribe(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: TeamAction::Describe,
            },
            Self::CreateAssignment(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: TeamAction::CreateAssignment,
            },
            Self::Dispatch(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: TeamAction::Dispatch { to: &call.args.to },
            },
            Self::Assignments(call) => Action::Team {
                team: call.args.team.as_deref(),
                action: TeamAction::Assignments,
            },
            Self::Ask(call) => on_assignment(call.args.team.as_deref(), Act::Ask),
            Self::Answer(call) => on_assignment(call.args.team.as_deref(), Act::Answer),
            Self::HandBack(call) => on_assignment(call.args.team.as_deref(), Act::HandBack),
            Self::Verify(call) => on_assignment(call.args.team.as_deref(), Act::Verify),
            Self::Decide(call) => on_assignment(call.args.team.as_deref(), Act::Decide),
            Self::Abandon(call) => on_assignment(call.args.team.as_deref(), Act::Abandon),
            Self::Reclaim(call) => on_assignment(call.args.team.as_deref(), Act::Reclaim),
        }
    }

    /// Who the call says it comes from; [`Caller::Nobody`] for `hello`, and for a call that
    /// carries neither a credential nor a session, or both.
    #[must_use]
    pub fn caller(&self) -> Caller<'_> {
        match self {
            Self::Hello(_) => Caller::Nobody,
            Self::DaemonStatus(call)
            | Self::DaemonStop(call)
            | Self::Health(call)
            | Self::Inbox(call)
            | Self::Status(call)
            | Self::SessionRegister(call)
            | Self::SessionEnd(call) => call.caller(),
            Self::SessionWait(call) => call.caller(),
            Self::TeamClose(call) => call.caller(),
            Self::View(call) => call.caller(),
            Self::TeamFound(call) => call.caller(),
            Self::Send(call) => call.caller(),
            Self::Start(call) => call.caller(),
            Self::Stop(call) | Self::Retry(call) => call.caller(),
            Self::TeamDescribe(call) => call.caller(),
            Self::TeamAttend(call) => call.caller(),
            Self::SessionTurnStart(call) => call.caller(),
            Self::SessionTurnEnd(call) => call.caller(),
            Self::SessionFault(call) => call.caller(),
            Self::CreateAssignment(call) => call.caller(),
            Self::Dispatch(call) => call.caller(),
            Self::Assignments(call) => call.caller(),
            Self::Ask(call) | Self::Answer(call) => call.caller(),
            Self::HandBack(call) => call.caller(),
            Self::Verify(call) => call.caller(),
            Self::Decide(call) => call.caller(),
            Self::Abandon(call) => call.caller(),
            Self::Reclaim(call) => call.caller(),
            Self::VerificationLog(call) => call.caller(),
        }
    }
}

/// An act on one assignment of `team`, for `domain::authorize`.
fn on_assignment(team: Option<&str>, act: Act) -> Action<'_> {
    Action::Team {
        team,
        action: TeamAction::OnAssignment(act),
    }
}

/// Who a call says it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller<'a> {
    /// No one: `hello`, or a call with neither a credential nor a session, or with both.
    Nobody,
    /// A participant, by its credential.
    Credential(&'a Credential),
    /// An attended session (FEAT-003).
    Session(&'a SessionCaller),
}

impl<T> Authenticated<T> {
    /// Who these params say the call comes from.
    #[must_use]
    pub fn caller(&self) -> Caller<'_> {
        match (&self.credential, &self.session) {
            (Some(credential), None) => Caller::Credential(credential),
            (None, Some(session)) => Caller::Session(session),
            (None, None) | (Some(_), Some(_)) => Caller::Nobody,
        }
    }
}

/// An attended session as its hook, server or extension names it on every call (FEAT-003
/// design, "Attending"). The session's identity comes from its agent, never from a tool's
/// parameters (AC-007): the hook input's or `_meta`'s session id, pi's session manager, or, for
/// Claude Code's MCP server, which is given none, the `claude` process it runs under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionCaller {
    /// The registration key, read from `attended.key` in the state directory.
    pub key: Credential,
    /// The session's agent.
    pub agent: SessionAgent,
    /// The agent's own session id; left out only by Claude Code's MCP server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The pid of the agent's process the session runs in: Claude Code's `claude` process, or
    /// pi's. Left out for Codex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<u32>,
    /// The session's working directory, an absolute path.
    pub directory: String,
    /// The `CODEX_HOME` the session's hooks run under; Codex only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_home: Option<String>,
    /// The `codex` the `PATH` of the session's hooks finds, an absolute path, which the daemon
    /// runs `codex queue` with; Codex only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_program: Option<String>,
}

/// The `CODEX_HOME` a Codex session's hook or server runs under, which the daemon runs `codex
/// queue` under: as its environment sets it, or Codex's own default, `~/.codex`. The hooks and
/// the server run under the same app-server, so both name the same home. `None` without either.
#[must_use]
pub fn codex_home_of_env() -> Option<String> {
    match std::env::var("CODEX_HOME") {
        Ok(home) if !home.is_empty() => Some(home),
        _ => {
            let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
            Some(
                std::path::Path::new(&home)
                    .join(".codex")
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }
}

/// The `codex` a Codex session's hook or server finds on its `PATH`, an absolute path: the first
/// executable file of that name. `None` when there is none.
#[must_use]
pub fn codex_program_of_env() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    let cwd = std::env::current_dir().ok()?;
    codex_program_in(&path, &cwd)
}

/// The first executable file named `codex` in the directories of `path`, as the shell finds it:
/// an empty or relative entry is taken from `cwd`. Given as an absolute path.
#[must_use]
pub fn codex_program_in(path: &std::ffi::OsStr, cwd: &std::path::Path) -> Option<String> {
    use std::os::unix::fs::PermissionsExt as _;
    std::env::split_paths(path)
        .map(|dir| cwd.join(dir).join("codex"))
        .find(|file| {
            std::fs::metadata(file)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .map(|file| file.to_string_lossy().into_owned())
}

/// The agent of an attended session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum SessionAgent {
    /// Claude Code.
    #[serde(rename = "claude-code")]
    ClaudeCode,
    /// Codex.
    #[serde(rename = "codex")]
    Codex,
    /// pi.
    #[serde(rename = "pi")]
    Pi,
}

impl SessionAgent {
    /// The agent's name on the wire and in the store.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Pi => "pi",
        }
    }
}

/// The params of `team.attend`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttendArgs {
    /// One of the Human's open teams, by name.
    pub team: String,
}

/// The answer of `session.register`, `session.end` and `team.attend`: the session, and the team
/// it attends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionState {
    /// The session's id in Descant.
    pub session: u64,
    /// The team it attends, by name; `None` when it attends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attends: Option<String>,
    /// The Human's open teams, by name, any of which it may attend.
    #[serde(default)]
    pub open_teams: Vec<String>,
    /// The Human's role card in the team it attends (D-015); `None` when it attends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    /// Whether the team it attends has work rules: an agent that takes a changed tool list
    /// lists the work tools only while this holds (FEAT-004 design, decision 5).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub work: bool,
}

/// The params of `session.turn_start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnStartArgs {
    /// The agent's own id of the turn: Claude Code's `prompt_id`, Codex's `turn_id`.
    pub agent_turn: String,
    /// The marks of wakes, `descant-wake:<nonce>`, in the turn's prompt: a turn whose prompt
    /// holds none of the wakes Descant gave is the person's. Only the marks are sent, never
    /// the prompt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wakes: Vec<String>,
}

/// The params of `session.wait`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WaitArgs {
    /// The agent's id of the turn whose end started the waiter: a waiter that reaches the daemon
    /// after a later turn of its session started is released at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_turn: Option<String>,
    /// The agent reports the session idle as it makes the call, as pi's extension does with
    /// `ctx.isIdle()`: a session whose state the daemon does not know, since it started, is then
    /// idle. Left out, or false, it changes nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub idle: bool,
}

/// The params of `session.fault`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FaultArgs {
    /// The agent's event whose input could not be read, such as `UserPromptSubmit`.
    pub event: String,
    /// What could not be read, in words; never the input itself.
    pub message: String,
}

/// The answer of `session.fault`: the fault is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Faulted {}

/// The answer of `session.wait`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Waited {
    /// The wake's text, for the agent, ending with its mark `descant-wake:<nonce>`; `None` when
    /// the waiter was released without a wake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<String>,
}

/// The answer of `session.turn_start`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct TurnStarted {
    /// The batch for the agent to be given in this turn, ending with its mark; `None` when no
    /// turn was opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    /// The Human's role card in the team the session attends (D-015), for an agent that adds it
    /// to each turn's system prompt, as pi's extension does; `None` when it attends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    /// Whether the team the session attends has work rules, for an agent that lists the work
    /// tools only while this holds, as pi's extension does (FEAT-004 design, decision 5).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub work: bool,
}

/// How the agent says a turn of an attended session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TurnOutcome {
    /// It ended by itself.
    Completed,
    /// It was interrupted.
    Interrupted,
}

/// The params of `session.turn_end`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnEndArgs {
    /// The agent's own id of the turn that ended.
    pub agent_turn: String,
    /// How it ended.
    pub outcome: TurnOutcome,
    /// The batch marks found in the session's transcript: a completed turn acknowledges its
    /// batch only when its mark is among them, which shows the batch reached the agent.
    #[serde(default)]
    pub marks: Vec<String>,
}

/// What `session.turn_end` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Settled {
    /// The turn completed: its batch is acknowledged.
    Completed,
    /// The turn ended unfinished: its batch is pending again, marked given again.
    Unfinished,
    /// The end named a turn that is not open; it is in the team's record and settled nothing.
    Stray,
    /// No turn holds a batch for this end.
    Nothing,
}

/// The answer of `session.turn_end`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnEnded {
    /// What the end did.
    pub settled: Settled,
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
    /// The caller's credential, read from its credential file. A call with neither this nor
    /// a session, or with both, is refused as [`Refusal::NotRegistered`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<Credential>,
    /// The attended session making the call, instead of a credential (FEAT-003).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionCaller>,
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
    /// What the mail is; a mail without one is shown without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MailKind>,
    /// The mail this one answers: one the sender sent or received in the team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u64>,
}

/// What a mail is (CHG-001, decision 3). In a team with work rules, `task`, `handback` and
/// `rework` come only from the work tools; `alert` only from Descant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MailKind {
    /// Work given to the recipient.
    Task,
    /// Work handed back.
    Handback,
    /// Work sent back to be done again.
    Rework,
    /// A question.
    Ask,
    /// Anything else.
    Note,
    /// Descant's own report, such as a held worker's.
    Alert,
}

impl MailKind {
    /// The kind as it appears on the wire.
    #[must_use]
    pub fn name(self) -> &'static str {
        mail::MailKind::from(self).name()
    }
}

impl From<MailKind> for mail::MailKind {
    fn from(kind: MailKind) -> Self {
        match kind {
            MailKind::Task => Self::Task,
            MailKind::Handback => Self::Handback,
            MailKind::Rework => Self::Rework,
            MailKind::Ask => Self::Ask,
            MailKind::Note => Self::Note,
            MailKind::Alert => Self::Alert,
        }
    }
}

impl From<mail::MailKind> for MailKind {
    fn from(kind: mail::MailKind) -> Self {
        match kind {
            mail::MailKind::Task => Self::Task,
            mail::MailKind::Handback => Self::Handback,
            mail::MailKind::Rework => Self::Rework,
            mail::MailKind::Ask => Self::Ask,
            mail::MailKind::Note => Self::Note,
            mail::MailKind::Alert => Self::Alert,
        }
    }
}

/// The params of `create_assignment`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CreateAssignmentArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// What the assignment asks for, in words, for its assignee.
    pub outcome: MailText,
    /// The commit it starts from: any revision Git resolves in the team's repository, such as
    /// `HEAD` or a branch; recorded as the commit's full id.
    pub base: String,
    /// Whether its assignee writes commits within `scope`; a read-only one is answered in words.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub writable: bool,
    /// For a writable one, the paths it may change, relative to the repository's top: each a
    /// file or a directory, `.` for all. Left out for a read-only one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
}

/// The result of `create_assignment`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssignmentCreated {
    /// The assignment's id.
    pub assignment: u64,
    /// The full id of its base commit.
    pub base: String,
}

/// The params of `dispatch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DispatchArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The assignment's id.
    pub assignment: u64,
    /// The assignee: a participant id or a role name that one participant holds.
    pub to: String,
}

/// The result of `dispatch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Dispatched {
    /// The assignment's id.
    pub assignment: u64,
    /// The assignee's participant id.
    pub to: u64,
    /// The id of the notice mailed to the assignee, of kind `task`; absent when the caller
    /// dispatched to itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<u64>,
}

/// The params of `ask`, `answer` and `hand_back`: an assignment and a text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssignmentText {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The assignment's id.
    pub assignment: u64,
    /// The question, the answer, or what a read-only assignment hands back, in words.
    pub text: MailText,
}

/// The params of `hand_back`: an assignment, with a text for a read-only one, and for a
/// writable one the commit handed back, if the caller names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HandBackArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The assignment's id.
    pub assignment: u64,
    /// What a read-only assignment hands back, in words; a writable one takes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<MailText>,
    /// For a writable assignment, the commit handed back, which must be the copy's `HEAD`; left
    /// out, `HEAD` is taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// The params of `verify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The handed-back assignment's id; its latest candidate is verified.
    pub assignment: u64,
}

/// The result of `verify`: the run queued, and the commit it will run on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerificationQueued {
    /// The assignment's id.
    pub assignment: u64,
    /// The run's id, which its result and `descant verification log` name.
    pub run: u64,
    /// The full id of the commit it runs on: the assignment's latest candidate.
    pub commit: String,
    /// The id of the event recorded in the assignment's history.
    pub event: u64,
}

/// The params of `verification.log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerificationLogArgs {
    /// The run's id.
    pub run: u64,
}

/// One verification run, with the commit it ran on: a result is never given without it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerificationRun {
    /// The run's id.
    pub run: u64,
    /// The assignment whose candidate it runs on.
    pub assignment: u64,
    /// The full id of the commit it runs on.
    pub commit: String,
    /// `queued`, `running`, or how it ended: `passed` (the command exited 0), `failed` (any
    /// other exit), `untrustworthy` (killed at its timeout, ended by a signal, its log over the
    /// cap, or cut short by the daemon), `undefined` (no verification file at the base, or one
    /// that does not parse), or `cancelled`.
    pub state: String,
    /// The command's exit code, when it exited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Whether ignored files were kept in the verification copy, once it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_ignored: Option<bool>,
    /// Why it is undefined or untrustworthy, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The file its output went to, once it ran: in the state directory, readable by the Human
    /// alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
}

/// What a decision on a handed-back assignment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DecisionKind {
    /// Accept what was handed back. The assignment ends.
    Accept,
    /// Return it to its assignee, with a reason, to be done again.
    SendBack,
    /// End it, with a reason.
    Abandon,
}

/// The params of `decide`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DecideArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The assignment's id.
    pub assignment: u64,
    /// What is decided.
    pub decision: DecisionKind,
    /// Why, in words: needed to send back or abandon, and with `override`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<MailText>,
    /// For accepting a writable assignment, the candidate accepted, by number: it must be the
    /// latest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<u32>,
    /// Accept although the candidate has contested paths or lacks a passed verification the
    /// role requires, for `reason`.
    #[serde(
        default,
        rename = "override",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub override_: bool,
}

/// The params of `abandon`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AbandonArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The assignment's id.
    pub assignment: u64,
    /// Why, in words.
    pub reason: MailText,
}

/// The params of `reclaim`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReclaimArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The id of the dispatched assignment whose assignee has stopped.
    pub assignment: u64,
}

/// The result of `ask`, `answer`, `hand_back`, `decide`, `abandon` and `reclaim`: the
/// transition recorded, and the notices it mailed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Transitioned {
    /// The assignment's id.
    pub assignment: u64,
    /// Where it is now.
    pub state: AssignmentState,
    /// The id of the event recorded in its history.
    pub event: u64,
    /// For a writable assignment's handback, the number of the candidate recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<u32>,
    /// The notices mailed about it, one per recipient; the caller gets none.
    pub notices: Vec<NoticeSent>,
}

/// One notice of a transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoticeSent {
    /// Its recipient's participant id.
    pub to: u64,
    /// The mail's id.
    pub mail: u64,
}

/// The params of `assignments`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct AssignmentsArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// One assignment, by id, to be given with its history; left out for the team's list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<u64>,
    /// With accepted and abandoned assignments too; by default only those not yet final.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all: bool,
}

/// The result of `assignments`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Assignments {
    /// The team's assignments, newest first, at most 200; or the one asked for, with its
    /// history.
    pub assignments: Vec<AssignmentStatus>,
}

/// One assignment in [`Assignments`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssignmentStatus {
    /// Its id.
    pub assignment: u64,
    /// Where it is in its lifecycle.
    pub state: AssignmentState,
    /// What it asks for.
    pub outcome: MailText,
    /// The full id of its base commit.
    pub base: String,
    /// Whether its assignee writes commits.
    pub writable: bool,
    /// The paths a writable one may change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
    /// The participant that created it.
    pub creator: u64,
    /// Its assignee, once dispatched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<u64>,
    /// The participant that dispatched it last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatcher: Option<u64>,
    /// When it was created, in seconds since the Unix epoch.
    pub created_at: i64,
    /// Every event, oldest first, when this one assignment was asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<AssignmentEvent>,
    /// Its verification runs, oldest first, each with the commit it ran on, when this one
    /// assignment was asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verifications: Vec<VerificationRun>,
}

/// Where an assignment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentState {
    /// Created, not dispatched.
    Created,
    /// Dispatched to its assignee.
    Dispatched,
    /// Handed back, to be decided.
    HandedBack,
    /// Accepted. Final.
    Accepted,
    /// Abandoned. Final.
    Abandoned,
}

impl From<descant_domain::assignment::State> for AssignmentState {
    fn from(state: descant_domain::assignment::State) -> Self {
        use descant_domain::assignment::State as S;
        match state {
            S::Created => Self::Created,
            S::Dispatched => Self::Dispatched,
            S::HandedBack => Self::HandedBack,
            S::Accepted => Self::Accepted,
            S::Abandoned => Self::Abandoned,
        }
    }
}

/// One event of an assignment's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssignmentEvent {
    /// The event's id.
    pub event: u64,
    /// What happened, such as `created` or `dispatched`.
    pub kind: String,
    /// The participant that acted; absent for Descant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<u64>,
    /// When, in seconds since the Unix epoch.
    pub at: i64,
    /// The event's details, as JSON text: for a dispatch its assignee, for a question or an
    /// answer its text.
    pub details: MailText,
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
    /// The texts of the prompt files the score names, by the path its `prompt_file` keys give,
    /// as the founding client read them (CHG-001, "Role cards"); the daemon checks them again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub prompts: BTreeMap<String, String>,
}

/// A score as a founding client read it: its name, its text, and its prompt files' texts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadScore {
    /// The score's name, such as `slp` or a file's name without `.toml`.
    pub name: String,
    /// The score itself, as TOML.
    pub text: String,
    /// The texts of the prompt files it names, by the path its `prompt_file` keys give.
    pub prompts: BTreeMap<String, String>,
}

/// The params of `team.close`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CloseArgs {
    /// The team, by name: always named.
    pub team: String,
}

/// The result of `team.close`: the team takes no call, and its workers have stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CloseResult {
    /// How many workers the team had; each has stopped.
    pub workers: u64,
    /// How many of its mails are not acknowledged; they are kept, and nothing will acknowledge
    /// them.
    pub unacknowledged: u64,
}

/// The result of `status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// Every team, in the order they were founded; a closed one with its name alone.
    pub teams: Vec<TeamStatus>,
}

/// One team in [`Status`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TeamStatus {
    /// The team's name.
    pub name: String,
    /// The score it was founded from.
    pub score: String,
    /// Whether it is closed; then every list below is empty.
    pub closed: bool,
    /// Its participants, in the order they joined.
    pub participants: Vec<ParticipantStatus>,
    /// Its mail not yet acknowledged, oldest first, without its text; of the mail to the
    /// Human, which no turn acknowledges in Phase 1, only the latest 20.
    pub mail: Vec<MailStatus>,
    /// Whether older unread mail to the Human is left out of `mail` and `waiting`; `inbox`
    /// shows it all.
    pub older_human_mail: bool,
    /// Its latest refusals, newest first: calls refused, and tools an agent was refused.
    pub refusals: Vec<RefusalEntry>,
    /// What waits, why, and who must act.
    pub waiting: Vec<WaitingEntry>,
    /// For an open team with work rules, its open assignments (FEAT-004); absent for a
    /// conversation-only team, which has no work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<TeamWork>,
}

/// The work of a team with work rules, in [`TeamStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct TeamWork {
    /// Every assignment not yet final, oldest first; `assignments` with `all` lists the final
    /// ones too.
    pub assignments: Vec<OpenAssignment>,
}

/// One assignment not yet final, in [`TeamWork`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpenAssignment {
    /// Its id.
    pub assignment: u64,
    /// Where it is in its lifecycle.
    pub state: AssignmentState,
    /// Whether its assignee writes commits.
    pub writable: bool,
    /// Its assignee, once dispatched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<u64>,
    /// The lease it holds, while one is preparing or live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<LeaseStatus>,
    /// Its latest candidate, once a writable one was handed back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<CandidateStatus>,
    /// Its latest verification run, with the commit it ran on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<VerificationRun>,
}

/// A lease an assignment holds, in [`OpenAssignment`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LeaseStatus {
    /// Its id.
    pub lease: u64,
    /// `preparing`, while the holder's copy is made ready, or `live`.
    pub state: String,
    /// The participant holding it.
    pub holder: u64,
    /// The holder's isolation level, `none` or `worktree`. Neither contains anything: the
    /// holder can write anywhere the Human can, the team's repository and other writers' copies
    /// included; a lease and a scope prevent collisions between cooperating writers, and the
    /// checks at handback detect what a writer changed in its own copy, not elsewhere.
    pub isolation: String,
}

/// An assignment's latest candidate, in [`OpenAssignment`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CandidateStatus {
    /// Its number, from 1 per assignment.
    pub candidate: u32,
    /// The full id of its commit.
    pub commit: String,
    /// How many of the paths it changed are outside the assignment's scope.
    pub outside: u32,
    /// How many of those another open candidate of the team changed too.
    pub contested: u32,
    /// The first 10 contested paths, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contested_paths: Vec<String>,
}

/// One participant in [`TeamStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParticipantStatus {
    /// Its participant id.
    pub participant: u64,
    /// Its role.
    pub role: String,
    /// The Human, or a worker; for a worker, its agent and isolation level follow.
    pub state: ParticipantState,
    /// The agent a worker runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// A worker's isolation level, `none` or `worktree`. Neither contains anything: the
    /// worker can write anywhere the Human can, the team's repository and other writers' copies
    /// included; at `worktree` a lease and a scope prevent collisions between cooperating writers,
    /// and the checks at handback detect what a writer changed in its own copy, not elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<String>,
    /// The participant that started a worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<u64>,
    /// When the worker is held after failed turns of its provider, its retries since its last
    /// completed turn; `retry` offers its mail again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<u32>,
}

/// What a participant is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantState {
    /// The Human.
    Human,
    /// A worker whose process runs.
    Running,
    /// A worker with no process.
    Stopped,
    /// A worker whose stop failed: something of it may still run.
    Unconfirmed,
}

/// One mail in [`TeamStatus`] or a [`MailPage`], without its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MailStatus {
    /// The mail's id.
    pub mail: u64,
    /// The sender's participant id.
    pub from: u64,
    /// The recipient's participant id.
    pub to: u64,
    /// Where it is; `status` gives only mail not yet acknowledged.
    pub state: MailState,
    /// It was offered before in a turn that did not complete.
    pub redelivered: bool,
    /// What the mail is, if it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MailKind>,
    /// The mail it answers, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u64>,
}

/// Where a mail is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MailState {
    /// Recorded, waiting to be offered.
    Recorded,
    /// Offered in the recipient's open turn.
    Offered,
    /// The recipient's turn on it completed. Final.
    Acknowledged,
}

/// The params of `view`: none, for every team; or a team and a mail of it, for the page of
/// that team's mail before the mail. Both or neither.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct ViewArgs {
    /// The team whose older mail is asked for, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The mail id the page ends before: the oldest one shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<u64>,
}

/// The result of `view`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct View {
    /// What `status` answers; empty when a page of one team's mail was asked for.
    pub teams: Vec<TeamStatus>,
    /// Each open team's latest mail, in the order the teams were founded; or the one page
    /// asked for.
    pub mail: Vec<MailPage>,
}

/// A page of one team's mail in [`View`], newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MailPage {
    /// The team's name.
    pub team: String,
    /// At most 50 mails in every state, newest first, without their text.
    pub mails: Vec<MailStatus>,
    /// Whether the team has mail older than the last of `mails`: `view` with the team and that
    /// mail's id gives the page before it.
    pub older: bool,
}

/// One refusal in [`TeamStatus`], as the team's record holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RefusalEntry {
    /// The participant refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participant: Option<u64>,
    /// A refused call starts with its refusal code; a tool an agent was refused says so.
    pub detail: String,
    /// When, in seconds since the Unix epoch.
    pub at: i64,
}

/// One item of the waiting view in [`TeamStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WaitingEntry {
    /// What waits: the one of `mail`, `worker`, `assignment` and `lease` this item is about.
    pub subject: WaitingSubject,
    /// The mail that waits, if a mail does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail: Option<u64>,
    /// The worker that waits, if a worker does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<u64>,
    /// The assignment that waits, if one does, or whose lease does (FEAT-004).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<u64>,
    /// The lease that waits, if one does, or the one the waiting assignment holds (FEAT-004).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<u64>,
    /// The reason's stable name, such as `silent` or `recipient_stopped`.
    pub reason: String,
    /// The reason in words.
    pub detail: String,
    /// The participant who must act; absent when Descant itself will, or when `right` names
    /// who must.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party: Option<u64>,
    /// When whichever participant holds a role with this work right must act, the right, such
    /// as `dispatch` or `decide` (FEAT-004).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<String>,
    /// The roles of the team's score with `right`, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
}

/// What a waiting item is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitingSubject {
    /// A mail.
    Mail,
    /// A worker.
    Worker,
    /// An assignment (FEAT-004).
    Assignment,
    /// A lease (FEAT-004).
    Lease,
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
    /// The agent a new worker runs (`claude-code`, `codex` or `pi`), instead of what the Human's
    /// `config.toml` sets for its role; only the Human names one, and the worker keeps it for
    /// each start again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The model a new worker runs, instead of what `config.toml` sets for its role; only the
    /// Human names one, and the worker keeps it for each start again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The params of `stop` and `retry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StopArgs {
    /// The team, by name; may be left out when the caller is in exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// The worker to stop or retry.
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
    /// Every role of the team, with its description when the score gives one.
    #[serde(default)]
    pub roles: Vec<RoleEntry>,
    /// The caller's role card (D-015): Descant's team text, then the score's prompts.
    #[serde(default)]
    pub card: String,
}

/// A role in [`TeamDescription`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoleEntry {
    /// The role's name.
    pub role: String,
    /// What it is for, in one line, when the score says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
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
    /// What the mail is, if it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MailKind>,
    /// The mail it answers, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u64>,
    /// The mail's text.
    pub body: MailText,
}

/// The result of `stop`: the worker's process has ended, and its open turn with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct StopResult {}

/// The result of `retry`: the worker's retries since its last completed turn, this one
/// included. Its batch is offered again when it runs, else at its next start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RetryResult {
    /// The worker retried.
    pub participant: u64,
    /// Its retries since its last completed turn.
    pub retries: u32,
}

/// The result of `team.found`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FoundResult {
    /// The team's name.
    pub team: String,
    /// The Human's participant id in it.
    pub participant: u64,
    /// The role the Human takes: the score's founder.
    pub role: String,
    /// That role's card (D-015), for the session that founded the team.
    #[serde(default)]
    pub card: String,
}

/// The result of `start`: the worker's process has started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartResult {
    /// The worker's participant id: new, or the one started again.
    pub participant: u64,
    /// The worker's isolation level, `none` or `worktree`. Neither contains anything: the
    /// worker can write anywhere the Human can, the team's repository and other writers' copies
    /// included; at `worktree` a lease and a scope prevent collisions between cooperating writers,
    /// and the checks at handback detect what a writer changed in its own copy, not elsewhere.
    pub isolation: String,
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
    /// Whether it was closed.
    pub closed: bool,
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
    /// The latest input of each agent and event that an attended session's hook or the pi
    /// extension could not read since the daemon started, by `session.fault`.
    #[serde(default)]
    pub faults: Vec<InputFault>,
    /// The Git the daemon runs, when an open team has work rules (FEAT-004); absent when none
    /// has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitHealth>,
}

/// The Git the daemon runs, in [`Health`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitHealth {
    /// The version found on the daemon's `PATH`; absent when none could be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// What is wrong with it, missing or too old; absent when nothing is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
}

/// An input an attended session's hook or the pi extension could not read, in [`Health`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InputFault {
    /// The agent, such as `codex`.
    pub agent: String,
    /// The event whose input could not be read.
    pub event: String,
    /// The agent's version installed, as [`AgentHealth`] gives it; absent when not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// What could not be read, in words.
    pub message: String,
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
    /// The mail's kind is not one the sender may give it.
    KindReserved,
    /// The mail named is not one the caller sent or received in the team.
    UnknownMail,
    /// The worker named for a retry is not held.
    NotHeld,
    /// The worker was retried three times without a completed turn: only the Human may retry
    /// it again.
    RetriesExhausted,
    /// The score has work rules, and the team's directory is in no Git repository.
    NotARepository,
    /// The score's work rights do not let the caller do this, or the team has no work rules.
    WorkNotAllowed,
    /// The team has no such assignment.
    UnknownAssignment,
    /// The assignment is not in a state this act is taken in.
    WrongState,
    /// The writer holds a lease already.
    WriterBusy,
    /// The scope overlaps one a live lease holds.
    ScopeConflict,
    /// The team has as many writers as it may.
    WriterLimit,
    /// The writer's copy could not be prepared.
    CopyUnusable,
    /// The copy's Git settings are not those Descant gave it.
    CopyTampered,
    /// The copy has uncommitted changes.
    CopyDirty,
    /// The copy is not on the assignment's branch.
    WrongBranch,
    /// The commit named is not the copy's HEAD.
    NotHead,
    /// The commit does not descend from the assignment's base.
    NotDescendant,
    /// The commit is the base or the previous candidate.
    NoChange,
    /// The candidate named is not the latest.
    NotLatest,
    /// Accepting needs an override with a reason.
    OverrideNeeded,
    /// The lease's holder runs or is being started.
    HolderRunning,
    /// The caller's lease was superseded by a reclaim.
    LeaseSuperseded,
}

impl Refusal {
    /// Every refusal, in the order of the design's list.
    pub const ALL: [Self; 33] = [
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
        Self::KindReserved,
        Self::UnknownMail,
        Self::NotHeld,
        Self::RetriesExhausted,
        Self::NotARepository,
        Self::WorkNotAllowed,
        Self::UnknownAssignment,
        Self::WrongState,
        Self::WriterBusy,
        Self::ScopeConflict,
        Self::WriterLimit,
        Self::CopyUnusable,
        Self::CopyTampered,
        Self::CopyDirty,
        Self::WrongBranch,
        Self::NotHead,
        Self::NotDescendant,
        Self::NoChange,
        Self::NotLatest,
        Self::OverrideNeeded,
        Self::HolderRunning,
        Self::LeaseSuperseded,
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
            Self::KindReserved => "kind_reserved",
            Self::UnknownMail => "unknown_mail",
            Self::NotHeld => "not_held",
            Self::RetriesExhausted => "retries_exhausted",
            Self::NotARepository => "not_a_repository",
            Self::WorkNotAllowed => "work_not_allowed",
            Self::UnknownAssignment => "unknown_assignment",
            Self::WrongState => "wrong_state",
            Self::WriterBusy => "writer_busy",
            Self::ScopeConflict => "scope_conflict",
            Self::WriterLimit => "writer_limit",
            Self::CopyUnusable => "copy_unusable",
            Self::CopyTampered => "copy_tampered",
            Self::CopyDirty => "copy_dirty",
            Self::WrongBranch => "wrong_branch",
            Self::NotHead => "not_head",
            Self::NotDescendant => "not_descendant",
            Self::NoChange => "no_change",
            Self::NotLatest => "not_latest",
            Self::OverrideNeeded => "override_needed",
            Self::HolderRunning => "holder_running",
            Self::LeaseSuperseded => "lease_superseded",
        }
    }
}

impl From<&authorize::Refusal> for Refusal {
    fn from(refusal: &authorize::Refusal) -> Self {
        use authorize::Refusal as R;
        match refusal {
            R::NotRegistered | R::HumanOnly(_) | R::SessionOnly => Self::NotRegistered,
            R::NotAMember(_)
            | R::TeamClosed(_)
            | R::InNoTeam
            | R::Replaced(_)
            | R::TeamNeeded(_) => Self::NotAMember,
            R::UnknownRecipient(_) => Self::UnknownRecipient,
            R::AmbiguousRecipient { .. } => Self::AmbiguousRecipient,
            R::UnknownRole(_) => Self::UnknownRole,
            R::RouteNotAllowed { .. } => Self::RouteNotAllowed,
            R::StartNotAllowed { .. } | R::NotItsStarter { .. } => Self::StartNotAllowed,
            R::RoleFull { .. } | R::TeamFull { .. } => Self::LimitReached,
            R::ClientIdReused { .. } => Self::ClientIdReused,
            R::KindReserved { .. } => Self::KindReserved,
            R::UnknownMail(_) => Self::UnknownMail,
            R::NotHeld(_) => Self::NotHeld,
            R::RetriesExhausted { .. } => Self::RetriesExhausted,
        }
    }
}

impl From<&descant_domain::assignment::WorkRefusal> for Refusal {
    fn from(refusal: &descant_domain::assignment::WorkRefusal) -> Self {
        use descant_domain::assignment::WorkRefusal as W;
        match refusal {
            W::NotARepository => Self::NotARepository,
            W::WorkNotAllowed { .. } => Self::WorkNotAllowed,
            W::UnknownAssignment(_) => Self::UnknownAssignment,
            W::WrongState { .. } => Self::WrongState,
            W::WriterBusy { .. } => Self::WriterBusy,
            W::ScopeConflict { .. } => Self::ScopeConflict,
            W::WriterLimit(_) => Self::WriterLimit,
            W::CopyUnusable(_) => Self::CopyUnusable,
            W::CopyTampered(_) => Self::CopyTampered,
            W::CopyDirty(_) => Self::CopyDirty,
            W::WrongBranch { .. } => Self::WrongBranch,
            W::NotHead { .. } => Self::NotHead,
            W::NotDescendant { .. } => Self::NotDescendant,
            W::NoChange(_) => Self::NoChange,
            W::NotLatest { .. } => Self::NotLatest,
            W::OverrideNeeded(_) => Self::OverrideNeeded,
            W::HolderRunning(_) => Self::HolderRunning,
            W::LeaseSuperseded(_) => Self::LeaseSuperseded,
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
