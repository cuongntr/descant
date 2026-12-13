//! The committed schema of the control channel (D-007), generated from this crate's types.
//!
//! One JSON Schema (draft 2020-12) document: every type is under `$defs`, where every `$ref`
//! resolves; the root accepts one line of the channel, a request or a response; `x-results`
//! names the type of each method's result, for generators of client code; `x-tools` gives each
//! agent tool's description, parameters and the method it calls, and `x-tool-error` what a
//! refused tool call answers ([`crate::tools`]).

use schemars::generate::SchemaSettings;
use serde_json::{Map, Value, json};

use crate::{
    AssignmentCreated, Assignments, CloseResult, DaemonStatus, Dispatched, Faulted, FoundResult,
    Health, HelloResult, Inbox, PROTOCOL_VERSION, Request, Response, RetryResult, SendResult,
    SessionState, StartResult, Status, StopResult, Stopping, TeamDescription, Transitioned,
    TurnEnded, TurnStarted, VerificationQueued, VerificationRun, View, Waited, tools,
};

/// Each method's result schema, by method name, in the order given.
macro_rules! results {
    ($generator:ident; $($method:literal => $result:ty,)*) => {
        Map::from_iter([$((
            $method.to_owned(),
            $generator.subschema_for::<$result>().to_value(),
        ),)*])
    };
}

/// The schema document.
#[must_use]
pub fn document() -> Value {
    let mut generator = SchemaSettings::draft2020_12().into_generator();
    let request = generator.subschema_for::<Request>();
    let response = generator.subschema_for::<Response>();
    let results = results!(generator;
        "hello" => HelloResult,
        "daemon.status" => DaemonStatus,
        "daemon.stop" => Stopping,
        "health" => Health,
        "team.found" => FoundResult,
        "team.close" => CloseResult,
        "status" => Status,
        "view" => View,
        "send" => SendResult,
        "start" => StartResult,
        "stop" => StopResult,
        "retry" => RetryResult,
        "team.describe" => TeamDescription,
        "inbox" => Inbox,
        "session.register" => SessionState,
        "session.end" => SessionState,
        "team.attend" => SessionState,
        "session.turn_start" => TurnStarted,
        "session.turn_end" => TurnEnded,
        "session.wait" => Waited,
        "session.fault" => Faulted,
        "create_assignment" => AssignmentCreated,
        "dispatch" => Dispatched,
        "assignments" => Assignments,
        "ask" => Transitioned,
        "answer" => Transitioned,
        "hand_back" => Transitioned,
        "verify" => VerificationQueued,
        "decide" => Transitioned,
        "abandon" => Transitioned,
        "reclaim" => Transitioned,
        "verification.log" => VerificationRun,
    );
    let tools = tools::document(&mut generator, &tools::Tool::WORKER);
    let attended_tools = tools::document(&mut generator, &tools::Tool::ATTENDED);
    let tool_error = generator.subschema_for::<tools::ToolError>().to_value();
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://descant.invalid/schema/control.schema.json",
        "title": "Descant control channel",
        "description": "One line of the control channel: a request or a response.",
        "x-protocol": PROTOCOL_VERSION,
        "anyOf": [request.to_value(), response.to_value()],
        "x-results": results,
        "x-tools": tools,
        "x-attended-tools": attended_tools,
        // Those an attended session lists while it attends no team with work rules, where its
        // agent takes a changed tool list (FEAT-004 design, decision 5).
        "x-attended-base-tools": tools::Tool::ATTENDED_BASE.map(tools::Tool::name),
        "x-tool-error": tool_error,
        "$defs": generator.take_definitions(true),
    })
}
