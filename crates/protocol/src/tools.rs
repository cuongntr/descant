//! The agent tools (FEAT-002 design, "Agent tools"; D-005): defined once here, so that every
//! coding agent sees the same names, parameters and refusal codes (AC-005). `descant mcp` serves
//! them to Claude Code and Codex; Descant's pi extension registers the same definitions, read
//! from the committed schema's `x-tools`.
//!
//! Each tool is one call of the control channel, made with the worker's credential and no team,
//! since a worker is in exactly one: `team` is `team.describe`, `send` is `send` and `start` is
//! `start`. A tool answers with the method's result as JSON; a refusal is an error whose text is
//! the JSON of a [`ToolError`] carrying the same code the CLI gets.
//!
//! A worker's set is chosen at its launch from its role ([`Tool::of_role`], FEAT-004 design,
//! "Tools and commands"): `team`, `send`, `start` and `retry`, and the work tools its rights and
//! its being a possible assignee can use; none of them for a role without rights. An attended
//! session (FEAT-003) has two tools more, `found` and `attend`, and makes each call as its
//! session, with the registration key, instead of a credential. Its work tools follow the
//! design's decision 5: a session whose agent takes a changed tool list, Claude Code's or pi's,
//! lists them only while it attends a team with work rules ([`Tool::ATTENDED_BASE`] otherwise);
//! a Codex session lists them always ([`Tool::ATTENDED`]), and each call is refused
//! `work_not_allowed` in a conversation-only team or before it attends one (CHG-002).

use schemars::generate::{SchemaGenerator, SchemaSettings};
use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use descant_domain::assignment::{self, Act};
use descant_domain::score::{RoleName, Score};

use crate::{
    AbandonArgs, AssignmentText, AssignmentsArgs, AttendArgs, Authenticated, Call,
    CreateAssignmentArgs, Credential, DecideArgs, DecisionKind, DispatchArgs, FoundArgs,
    HandBackArgs, MailKind, MailText, ReadScore, ReclaimArgs, Refusal, SendArgs, SessionCaller,
    StartArgs, StopArgs, TeamArgs, VerifyArgs,
};

/// What Descant's MCP server tells an agent at `initialize`: Descant's own text, the same for
/// every team (D-015).
pub const INSTRUCTIONS: &str = descant_domain::card::DESCANT_TEXT;

/// The params of the `team` tool: none.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TeamParams {}

/// The params of the `send` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendParams {
    /// The recipient: a participant id, such as the `from` of a mail you were given, or a role
    /// name that one participant holds.
    pub to: String,
    /// The mail's text.
    pub body: MailText,
    /// A new identifier of your own for this mail, such as a few random words. Give the same
    /// one again only to retry this mail, which is then recorded once.
    pub client_id: String,
    /// What the mail is: `ask` for a question, `note` for anything else. In a team with work
    /// rules, `task`, `handback` and `rework` come only from the work tools; `alert` is
    /// Descant's own and always refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MailKind>,
    /// The id of the mail this one answers: one you sent or were given in this team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u64>,
}

/// The params of the `start` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartParams {
    /// The role to start a new worker for.
    pub role: String,
}

/// The params of the `retry` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RetryParams {
    /// The held worker's participant id, as Descant's alert about it names it.
    pub participant: u64,
}

/// The params of the `create_assignment` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateAssignmentParams {
    /// What the assignment asks for, in words, for whoever it is dispatched to.
    pub outcome: MailText,
    /// The commit it starts from: any revision Git resolves in the team's repository, such as
    /// `HEAD`, a branch or a commit id.
    pub base: String,
    /// Whether its assignee writes commits within `scope`; by default it is read-only, answered
    /// in words.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub writable: bool,
    /// For a writable assignment, the paths it may change, relative to the repository's top:
    /// each a file or a directory, `.` for all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
}

/// The params of the `dispatch` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DispatchParams {
    /// The assignment's id, as `create_assignment` or `assignments` gave it.
    pub assignment: u64,
    /// The assignee: a participant id, or a role name that one participant holds.
    pub to: String,
}

/// The params of the `ask` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AskParams {
    /// The id of the assignment dispatched to you.
    pub assignment: u64,
    /// Your question, in words.
    pub text: MailText,
}

/// The params of the `answer` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerParams {
    /// The id of the assignment the question is on, as its notice names it.
    pub assignment: u64,
    /// Your answer, in words.
    pub text: MailText,
}

/// The params of the `hand_back` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandBackParams {
    /// The id of the assignment dispatched to you.
    pub assignment: u64,
    /// For a read-only assignment: what it asked for, in words, your findings or your answer.
    /// A writable one takes none: say what you did in your commit's message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<MailText>,
    /// For a writable assignment: the commit you hand back, which must be your copy's `HEAD`
    /// on the assignment's branch; left out, `HEAD` is taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// The params of the `verify` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifyParams {
    /// The id of the handed-back assignment whose latest candidate is to be verified.
    pub assignment: u64,
}

/// The params of the `decide` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecideParams {
    /// The id of the handed-back assignment.
    pub assignment: u64,
    /// `accept` what was handed back, `send_back` to have it done again, or `abandon` it.
    pub decision: DecisionKind,
    /// Why, in words: needed to send back or abandon, and with `override`; the assignee reads
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<MailText>,
    /// To accept a writable assignment: the number of its latest candidate, as its handback
    /// notice names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<u32>,
    /// Accept although the candidate changed paths another writer holds or another open
    /// candidate changed, or has no passed verification your role requires; give the reason.
    #[serde(
        default,
        rename = "override",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub override_: bool,
}

/// The params of the `abandon` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AbandonParams {
    /// The id of the created or dispatched assignment.
    pub assignment: u64,
    /// Why, in words; its assignee and dispatcher read it.
    pub reason: MailText,
}

/// The params of the `reclaim` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReclaimParams {
    /// The id of the dispatched assignment whose assignee has stopped.
    pub assignment: u64,
}

/// The params of the `assignments` tool.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssignmentsParams {
    /// One assignment's id, to see it with its history; left out for the team's list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<u64>,
    /// With accepted and abandoned assignments too; by default only those not yet final.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all: bool,
}

/// The params of the `found` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FoundParams {
    /// A shipped score's name, such as `lead-peer`, or a score file's absolute path.
    pub score: String,
    /// The team's name; by default the score's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The params of the `attend` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttendParams {
    /// One of the Human's open teams, by name, as `team` lists them.
    pub team: String,
}

/// Who makes a tool's call: a worker by its credential, or an attended session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    /// A worker, with its credential.
    Worker(Credential),
    /// An attended session.
    Session(SessionCaller),
}

impl By {
    /// `args`, with this caller's credential or session.
    #[must_use]
    pub fn authenticated<T>(&self, args: T) -> Authenticated<T> {
        match self {
            Self::Worker(credential) => Authenticated {
                credential: Some(credential.clone()),
                session: None,
                args,
            },
            Self::Session(session) => Authenticated {
                credential: None,
                session: Some(session.clone()),
                args,
            },
        }
    }
}

/// What a refused or failed tool call answers, as JSON in the error's text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolError {
    /// The stable reason when the call was refused, the same code the CLI gets; absent when
    /// the call failed otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<Refusal>,
    /// What went wrong and how to go on, in words.
    pub message: String,
}

/// One tool: its name, what it does, and the call it makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// `team`.
    Team,
    /// `send`.
    Send,
    /// `start`.
    Start,
    /// `retry`.
    Retry,
    /// `create_assignment`.
    CreateAssignment,
    /// `dispatch`.
    Dispatch,
    /// `ask`.
    Ask,
    /// `answer`.
    Answer,
    /// `hand_back`.
    HandBack,
    /// `verify`.
    Verify,
    /// `decide`.
    Decide,
    /// `abandon`.
    Abandon,
    /// `reclaim`.
    Reclaim,
    /// `assignments`.
    Assignments,
    /// `found`, of an attended session only.
    Found,
    /// `attend`, of an attended session only.
    Attend,
}

impl Tool {
    /// Every tool a worker may be given, in the design's order: [`Tool::BASE`], then the work
    /// tools. A worker lists those of [`Tool::of_role`].
    pub const WORKER: [Self; 14] = [
        Self::Team,
        Self::Send,
        Self::Start,
        Self::Retry,
        Self::CreateAssignment,
        Self::Dispatch,
        Self::Ask,
        Self::Answer,
        Self::HandBack,
        Self::Verify,
        Self::Decide,
        Self::Abandon,
        Self::Reclaim,
        Self::Assignments,
    ];

    /// The tools every worker lists, whatever its role.
    pub const BASE: [Self; 4] = [Self::Team, Self::Send, Self::Start, Self::Retry];

    /// Every tool of an attended session, the same on every agent (REQ-006): every worker's
    /// tool, and `found` and `attend`. A Codex session lists them always; a Claude Code or pi
    /// session while it attends a team with work rules, and [`Tool::ATTENDED_BASE`] otherwise.
    pub const ATTENDED: [Self; 16] = [
        Self::Team,
        Self::Send,
        Self::Start,
        Self::Retry,
        Self::CreateAssignment,
        Self::Dispatch,
        Self::Ask,
        Self::Answer,
        Self::HandBack,
        Self::Verify,
        Self::Decide,
        Self::Abandon,
        Self::Reclaim,
        Self::Assignments,
        Self::Found,
        Self::Attend,
    ];

    /// An attended session's tools while it attends no team with work rules, for an agent that
    /// takes a changed tool list: [`Tool::ATTENDED`] without the work tools.
    pub const ATTENDED_BASE: [Self; 6] = [
        Self::Team,
        Self::Send,
        Self::Start,
        Self::Retry,
        Self::Found,
        Self::Attend,
    ];

    /// The act of a work tool, which a role's rights give or not; `None` for the others.
    #[must_use]
    pub fn act(self) -> Option<Act> {
        match self {
            Self::CreateAssignment => Some(Act::Create),
            Self::Dispatch => Some(Act::Dispatch),
            Self::Ask => Some(Act::Ask),
            Self::Answer => Some(Act::Answer),
            Self::HandBack => Some(Act::HandBack),
            Self::Verify => Some(Act::Verify),
            Self::Decide => Some(Act::Decide),
            Self::Abandon => Some(Act::Abandon),
            Self::Reclaim => Some(Act::Reclaim),
            Self::Assignments => Some(Act::List),
            Self::Team | Self::Send | Self::Start | Self::Retry | Self::Found | Self::Attend => {
                None
            }
        }
    }

    /// The tools a worker of `role` lists under `score`, chosen at its launch (FEAT-004 design,
    /// "Tools and commands"): [`Tool::BASE`], and each work tool whose act the role may make
    /// (`domain::assignment::acts`), in [`Tool::WORKER`]'s order. A role without rights, as
    /// every role of a conversation-only score, lists no work tool.
    #[must_use]
    pub fn of_role(score: &Score, role: &RoleName) -> Vec<Self> {
        let acts = assignment::acts(score, role);
        Self::WORKER
            .into_iter()
            .filter(|tool| tool.act().is_none_or(|act| acts.contains(&act)))
            .collect()
    }

    /// `set`'s names, joined by commas, as `descant mcp --tools` and pi's `--tools` take them.
    #[must_use]
    pub fn list(set: &[Self]) -> String {
        set.iter()
            .map(|tool| tool.name())
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The worker's tools a list of [`Tool::list`] names: each one of [`Tool::WORKER`], once.
    ///
    /// # Errors
    ///
    /// The name that is not a worker's tool, or is named twice, in words.
    pub fn parse_list(text: &str) -> Result<Vec<Self>, String> {
        let mut set = Vec::new();
        for name in text.split(',').filter(|name| !name.is_empty()) {
            let tool = Self::named(&Self::WORKER, name)
                .ok_or_else(|| format!("`{name}` is not a worker's tool"))?;
            if set.contains(&tool) {
                return Err(format!("`{name}` is named twice"));
            }
            set.push(tool);
        }
        Ok(set)
    }

    /// The tool's name; each agent shows it under its own prefix, such as Claude Code's
    /// `mcp__descant__send`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Team => "team",
            Self::Send => "send",
            Self::Start => "start",
            Self::Retry => "retry",
            Self::CreateAssignment => "create_assignment",
            Self::Dispatch => "dispatch",
            Self::Ask => "ask",
            Self::Answer => "answer",
            Self::HandBack => "hand_back",
            Self::Verify => "verify",
            Self::Decide => "decide",
            Self::Abandon => "abandon",
            Self::Reclaim => "reclaim",
            Self::Assignments => "assignments",
            Self::Found => "found",
            Self::Attend => "attend",
        }
    }

    /// The tool named `name` among `set`, if there is one.
    #[must_use]
    pub fn named(set: &[Self], name: &str) -> Option<Self> {
        set.iter().copied().find(|tool| tool.name() == name)
    }

    /// What the tool does, for the agent.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Team => {
                "Your team in Descant: your participant id and role, the participants and roles \
                 you may send mail to, and the roles you may start a worker for."
            }
            Self::Send => {
                "Send a mail to a participant of your team in Descant, by participant id or by \
                 role name. Mail is how you answer a mail you were given: its `from` is the \
                 sender's participant id; name its `mail` id in `reply_to`. The team's score \
                 decides whom you may message; a refusal says why, with a stable code."
            }
            Self::Start => {
                "Start a new worker in your team in Descant for a role the team's score lets you \
                 start. Answers with its participant id, which you can send mail to, and its \
                 isolation level, `none` or `worktree`: neither keeps it from writing anywhere \
                 your user can."
            }
            Self::Retry => {
                "Retry a worker you started that Descant holds after two failed turns of its \
                 model provider, as Descant's alert about it says: its mail is offered to it \
                 again. Retry once the provider may answer again; after three retries without a \
                 completed turn only the Human may retry it."
            }
            Self::CreateAssignment => {
                "Create an assignment in your team in Descant, if your role has the work right \
                 `create`: what it asks for, and the commit of the team's repository it starts \
                 from. Answers with its id; `dispatch` gives it to a participant."
            }
            Self::Dispatch => {
                "Dispatch a created assignment in your team in Descant to a participant, by \
                 participant id or by role name, if your role has the work right `dispatch`. The \
                 assignee is mailed a notice of kind `task`; it answers with `hand_back`. A \
                 writable one goes to a participant whose role may write, in its own copy of the \
                 repository, on the assignment's branch."
            }
            Self::Ask => {
                "Ask a question about an assignment dispatched to you in Descant. Its dispatcher \
                 and the participants who may answer get it as a notice of kind `ask`; the answer \
                 comes to you as mail."
            }
            Self::Answer => {
                "Answer a question on an assignment in your team in Descant, if your role has the \
                 work right `answer`: the assignee gets your answer as a notice in reply to the \
                 question's."
            }
            Self::HandBack => {
                "Hand back an assignment dispatched to you in Descant: a read-only one with what \
                 it asked for in words; a writable one once your work is committed on its \
                 branch in your copy, with nothing uncommitted left (commit first: a dirty copy \
                 is refused), naming the commit or leaving it to `HEAD`. Its dispatcher and the \
                 participants who may decide get a notice of kind `handback`, to accept it, send \
                 it back or abandon it."
            }
            Self::Verify => {
                "Have Descant run the verification of a handed-back assignment's latest \
                 candidate in your team, if your role has the work right `verify`: the command \
                 its repository names in `.descant/verification.toml` at the assignment's base, \
                 run in a copy of Descant's own at the candidate's commit. Runs go one at a time \
                 per team; you get the result as a notice naming the commit it ran on: \
                 `passed`, `failed`, `untrustworthy` or `undefined`."
            }
            Self::Decide => {
                "Decide on a handed-back assignment in your team in Descant, if your role has the \
                 work right `decide`: `accept` it, naming a writable one's latest candidate, \
                 `send_back` with a reason to have it done again, or `abandon` it with a reason. \
                 Accepting records the decision only; it changes no branch. A candidate with \
                 contested paths, or without a passed verification your role requires, is \
                 accepted only with `override` and a reason. Its assignee and dispatcher get a \
                 notice."
            }
            Self::Abandon => {
                "Abandon a created or dispatched assignment in your team in Descant, with a \
                 reason: one you created, if your role has the work right `create`, or any, if \
                 it has `decide`. Its assignee and dispatcher get a notice; a handed-back one is \
                 abandoned with `decide`."
            }
            Self::Reclaim => {
                "Reclaim a dispatched assignment in your team in Descant whose assignee is a \
                 worker that has stopped, if your role has the work right `dispatch`: its lease \
                 is taken back, the old holder's handback is then refused, and the assignment is \
                 created again, to be dispatched. A worker that runs, or is being started, is \
                 refused: stop it first. Its assignee and dispatcher get a notice."
            }
            Self::Assignments => {
                "The assignments of your team in Descant, newest first: each one's state, what \
                 it asks for, its base commit, creator, assignee and dispatcher. Name one to see \
                 its history: every event with who acted and when."
            }
            Self::Found => {
                "Found a team in Descant from a score, a shipped score's name such as \
                 `lead-peer` or a score file's absolute path, in this session's working \
                 directory; this session then attends it, as the Human's participant. Starts \
                 Descant when it is not running."
            }
            Self::Attend => {
                "Attend one of the Human's open teams in Descant, which `team` lists: this \
                 session then acts there as the Human's participant, taking the team from \
                 another session attending it."
            }
        }
    }

    /// The method the tool calls, for the schema's readers.
    #[must_use]
    pub fn method(self) -> &'static str {
        match self {
            Self::Team => "team.describe",
            Self::Send => "send",
            Self::Start => "start",
            Self::Retry => "retry",
            Self::CreateAssignment => "create_assignment",
            Self::Dispatch => "dispatch",
            Self::Ask => "ask",
            Self::Answer => "answer",
            Self::HandBack => "hand_back",
            Self::Verify => "verify",
            Self::Decide => "decide",
            Self::Abandon => "abandon",
            Self::Reclaim => "reclaim",
            Self::Assignments => "assignments",
            Self::Found => "team.found",
            Self::Attend => "team.attend",
        }
    }

    /// The JSON Schema of the tool's params, with nothing referred to outside it, as an agent
    /// is given it.
    #[must_use]
    pub fn input_schema(self) -> Value {
        let mut settings = SchemaSettings::draft07();
        settings.inline_subschemas = true;
        let mut generator = settings.into_generator();
        let mut schema = self.params_schema(&mut generator).to_value();
        if let Value::Object(map) = &mut schema {
            map.remove("$schema");
            map.remove("title");
        }
        schema
    }

    fn params_schema(self, generator: &mut SchemaGenerator) -> Schema {
        match self {
            Self::Team => generator.root_schema_for::<TeamParams>(),
            Self::Send => generator.root_schema_for::<SendParams>(),
            Self::Start => generator.root_schema_for::<StartParams>(),
            Self::Retry => generator.root_schema_for::<RetryParams>(),
            Self::CreateAssignment => generator.root_schema_for::<CreateAssignmentParams>(),
            Self::Dispatch => generator.root_schema_for::<DispatchParams>(),
            Self::Ask => generator.root_schema_for::<AskParams>(),
            Self::Answer => generator.root_schema_for::<AnswerParams>(),
            Self::HandBack => generator.root_schema_for::<HandBackParams>(),
            Self::Verify => generator.root_schema_for::<VerifyParams>(),
            Self::Decide => generator.root_schema_for::<DecideParams>(),
            Self::Abandon => generator.root_schema_for::<AbandonParams>(),
            Self::Reclaim => generator.root_schema_for::<ReclaimParams>(),
            Self::Assignments => generator.root_schema_for::<AssignmentsParams>(),
            Self::Found => generator.root_schema_for::<FoundParams>(),
            Self::Attend => generator.root_schema_for::<AttendParams>(),
        }
    }

    /// The call this tool makes with `arguments`, as `by`. `found`, whose score its caller
    /// reads first, is made by [`Tool::found`] instead.
    ///
    /// # Errors
    ///
    /// The arguments' fault, in words, when they are not the tool's params.
    // One arm per tool: the closed list reads best whole.
    #[allow(clippy::too_many_lines)]
    pub fn call(self, arguments: Value, by: &By) -> Result<Call, String> {
        // An agent may send no arguments, or `null`, for a tool that takes none.
        let arguments = if arguments.is_null() {
            json!({})
        } else {
            arguments
        };
        let fault = |e: serde_json::Error| format!("the arguments of `{}`: {e}", self.name());
        Ok(match self {
            Self::Team => {
                let TeamParams {} = serde_json::from_value(arguments).map_err(fault)?;
                Call::TeamDescribe(by.authenticated(TeamArgs { team: None }))
            }
            Self::Send => {
                let params: SendParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Send(by.authenticated(SendArgs {
                    team: None,
                    to: params.to,
                    client_id: params.client_id,
                    body: params.body,
                    kind: params.kind,
                    reply_to: params.reply_to,
                }))
            }
            Self::Start => {
                let params: StartParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Start(by.authenticated(StartArgs {
                    team: None,
                    role: Some(params.role),
                    participant: None,
                    // A tool's start runs what the Human's configuration sets.
                    agent: None,
                    model: None,
                }))
            }
            Self::Retry => {
                let params: RetryParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Retry(by.authenticated(StopArgs {
                    team: None,
                    participant: params.participant,
                }))
            }
            Self::CreateAssignment => {
                let params: CreateAssignmentParams =
                    serde_json::from_value(arguments).map_err(fault)?;
                Call::CreateAssignment(by.authenticated(CreateAssignmentArgs {
                    team: None,
                    outcome: params.outcome,
                    base: params.base,
                    writable: params.writable,
                    scope: params.scope,
                }))
            }
            Self::Dispatch => {
                let params: DispatchParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Dispatch(by.authenticated(DispatchArgs {
                    team: None,
                    assignment: params.assignment,
                    to: params.to,
                }))
            }
            Self::Assignments => {
                let params: AssignmentsParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Assignments(by.authenticated(AssignmentsArgs {
                    team: None,
                    assignment: params.assignment,
                    all: params.all,
                }))
            }
            Self::Ask => {
                let params: AskParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Ask(by.authenticated(AssignmentText {
                    team: None,
                    assignment: params.assignment,
                    text: params.text,
                }))
            }
            Self::Answer => {
                let params: AnswerParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Answer(by.authenticated(AssignmentText {
                    team: None,
                    assignment: params.assignment,
                    text: params.text,
                }))
            }
            Self::HandBack => {
                let params: HandBackParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::HandBack(by.authenticated(HandBackArgs {
                    team: None,
                    assignment: params.assignment,
                    text: params.text,
                    commit: params.commit,
                }))
            }
            Self::Verify => {
                let params: VerifyParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Verify(by.authenticated(VerifyArgs {
                    team: None,
                    assignment: params.assignment,
                }))
            }
            Self::Decide => {
                let params: DecideParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Decide(by.authenticated(DecideArgs {
                    team: None,
                    assignment: params.assignment,
                    decision: params.decision,
                    reason: params.reason,
                    candidate: params.candidate,
                    override_: params.override_,
                }))
            }
            Self::Abandon => {
                let params: AbandonParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Abandon(by.authenticated(AbandonArgs {
                    team: None,
                    assignment: params.assignment,
                    reason: params.reason,
                }))
            }
            Self::Reclaim => {
                let params: ReclaimParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Reclaim(by.authenticated(ReclaimArgs {
                    team: None,
                    assignment: params.assignment,
                }))
            }
            Self::Attend => {
                let params: AttendParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::TeamAttend(by.authenticated(AttendArgs { team: params.team }))
            }
            Self::Found => return Err("`found` is made by `Tool::found`".to_owned()),
        })
    }

    /// The params of a `found` call, for its caller to read the score they name.
    ///
    /// # Errors
    ///
    /// The arguments' fault, in words, when they are not `found`'s params.
    pub fn found_params(arguments: Value) -> Result<FoundParams, String> {
        let arguments = if arguments.is_null() {
            json!({})
        } else {
            arguments
        };
        serde_json::from_value(arguments).map_err(|e| format!("the arguments of `found`: {e}"))
    }

    /// The `team.found` call of `found`, as `by`: `score` as the client read it, founded in
    /// `directory`.
    #[must_use]
    pub fn found(by: &By, params: FoundParams, score: ReadScore, directory: String) -> Call {
        Call::TeamFound(by.authenticated(FoundArgs {
            score: score.name,
            score_text: score.text,
            directory,
            name: params.name,
            prompts: score.prompts,
        }))
    }
}

/// The tools of `set` for the committed schema: each one's description, its params by
/// reference into the document's `$defs`, and the method it calls, whose result `x-results`
/// names.
pub(crate) fn document(generator: &mut SchemaGenerator, set: &[Tool]) -> Value {
    let mut tools = Map::new();
    for &tool in set {
        let params = match tool {
            Tool::Team => generator.subschema_for::<TeamParams>(),
            Tool::Send => generator.subschema_for::<SendParams>(),
            Tool::Start => generator.subschema_for::<StartParams>(),
            Tool::Retry => generator.subschema_for::<RetryParams>(),
            Tool::CreateAssignment => generator.subschema_for::<CreateAssignmentParams>(),
            Tool::Dispatch => generator.subschema_for::<DispatchParams>(),
            Tool::Ask => generator.subschema_for::<AskParams>(),
            Tool::Answer => generator.subschema_for::<AnswerParams>(),
            Tool::HandBack => generator.subschema_for::<HandBackParams>(),
            Tool::Verify => generator.subschema_for::<VerifyParams>(),
            Tool::Decide => generator.subschema_for::<DecideParams>(),
            Tool::Abandon => generator.subschema_for::<AbandonParams>(),
            Tool::Reclaim => generator.subschema_for::<ReclaimParams>(),
            Tool::Assignments => generator.subschema_for::<AssignmentsParams>(),
            Tool::Found => generator.subschema_for::<FoundParams>(),
            Tool::Attend => generator.subschema_for::<AttendParams>(),
        };
        tools.insert(
            tool.name().to_owned(),
            json!({
                "description": tool.description(),
                "params": params.to_value(),
                "method": tool.method(),
            }),
        );
    }
    Value::Object(tools)
}
