//! The agent tools (FEAT-002 design, "Agent tools"; D-005): defined once here, so that every
//! coding agent sees the same names, parameters and refusal codes (AC-005). `descant mcp` serves
//! them to Claude Code and Codex; Descant's pi extension registers the same definitions, read
//! from the committed schema's `x-tools`.
//!
//! Each tool is one call of the control channel, made with the worker's credential and no team,
//! since a worker is in exactly one: `team` is `team.describe`, `send` is `send` and `start` is
//! `start`. A tool answers with the method's result as JSON; a refusal is an error whose text is
//! the JSON of a [`ToolError`] carrying the same code the CLI gets.

use schemars::generate::{SchemaGenerator, SchemaSettings};
use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Authenticated, Call, Credential, MailText, Refusal, SendArgs, StartArgs, TeamArgs};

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
}

/// The params of the `start` tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartParams {
    /// The role to start a new worker for.
    pub role: String,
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
}

impl Tool {
    /// Every tool, in the design's order.
    pub const ALL: [Self; 3] = [Self::Team, Self::Send, Self::Start];

    /// The tool's name; each agent shows it under its own prefix, such as Claude Code's
    /// `mcp__descant__send`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Team => "team",
            Self::Send => "send",
            Self::Start => "start",
        }
    }

    /// The tool named `name`, if there is one.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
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
                 sender's participant id. The team's score decides whom you may message; a \
                 refusal says why, with a stable code."
            }
            Self::Start => {
                "Start a new worker in your team in Descant for a role the team's score lets you \
                 start. Answers with its participant id, which you can send mail to."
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
        }
    }

    /// The call this tool makes with `arguments`, as `credential`'s participant.
    ///
    /// # Errors
    ///
    /// The arguments' fault, in words, when they are not the tool's params.
    pub fn call(self, arguments: Value, credential: Credential) -> Result<Call, String> {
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
                Call::TeamDescribe(Authenticated {
                    credential: Some(credential),
                    session: None,
                    args: TeamArgs { team: None },
                })
            }
            Self::Send => {
                let params: SendParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Send(Authenticated {
                    credential: Some(credential),
                    session: None,
                    args: SendArgs {
                        team: None,
                        to: params.to,
                        client_id: params.client_id,
                        body: params.body,
                    },
                })
            }
            Self::Start => {
                let params: StartParams = serde_json::from_value(arguments).map_err(fault)?;
                Call::Start(Authenticated {
                    credential: Some(credential),
                    session: None,
                    args: StartArgs {
                        team: None,
                        role: Some(params.role),
                        participant: None,
                        // A worker's start runs what the Human's configuration sets.
                        agent: None,
                        model: None,
                    },
                })
            }
        })
    }
}

/// The tools for the committed schema: each one's description, its params by reference into
/// the document's `$defs`, and the method it calls, whose result `x-results` names.
pub(crate) fn document(generator: &mut SchemaGenerator) -> Value {
    let mut tools = Map::new();
    for tool in Tool::ALL {
        let params = match tool {
            Tool::Team => generator.subschema_for::<TeamParams>(),
            Tool::Send => generator.subschema_for::<SendParams>(),
            Tool::Start => generator.subschema_for::<StartParams>(),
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
