//! The committed schema of the control channel (D-007), generated from this crate's types.
//!
//! One JSON Schema (draft 2020-12) document: every type is under `$defs`, where every `$ref`
//! resolves; the root accepts one line of the channel, a request or a response; `x-results`
//! names the type of each method's result, for generators of client code.

use schemars::generate::SchemaSettings;
use serde_json::{Map, Value, json};

use crate::{
    DaemonStatus, FoundResult, Health, HelloResult, PROTOCOL_VERSION, Request, Response,
    SendResult, StartResult, StopResult, Stopping,
};

/// The schema document.
#[must_use]
pub fn document() -> Value {
    let mut generator = SchemaSettings::draft2020_12().into_generator();
    let request = generator.subschema_for::<Request>();
    let response = generator.subschema_for::<Response>();
    let results = Map::from_iter([
        (
            "hello".to_owned(),
            generator.subschema_for::<HelloResult>().to_value(),
        ),
        (
            "daemon.status".to_owned(),
            generator.subschema_for::<DaemonStatus>().to_value(),
        ),
        (
            "daemon.stop".to_owned(),
            generator.subschema_for::<Stopping>().to_value(),
        ),
        (
            "health".to_owned(),
            generator.subschema_for::<Health>().to_value(),
        ),
        (
            "team.found".to_owned(),
            generator.subschema_for::<FoundResult>().to_value(),
        ),
        (
            "send".to_owned(),
            generator.subschema_for::<SendResult>().to_value(),
        ),
        (
            "start".to_owned(),
            generator.subschema_for::<StartResult>().to_value(),
        ),
        (
            "stop".to_owned(),
            generator.subschema_for::<StopResult>().to_value(),
        ),
    ]);
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://descant.invalid/schema/control.schema.json",
        "title": "Descant control channel",
        "description": "One line of the control channel: a request or a response.",
        "x-protocol": PROTOCOL_VERSION,
        "anyOf": [request.to_value(), response.to_value()],
        "x-results": results,
        "$defs": generator.take_definitions(true),
    })
}
