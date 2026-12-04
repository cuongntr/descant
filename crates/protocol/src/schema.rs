//! The committed schema of the control channel (D-007), generated from this crate's types.

use schemars::schema_for;
use serde_json::{Value, json};

use crate::{DaemonStatus, HelloResult, PROTOCOL_VERSION, Request, Response, SendResult, Stopping};

/// The schema document: the request, the response, and each method's result.
#[must_use]
pub fn document() -> Value {
    json!({
        "title": "Descant control channel",
        "protocol": PROTOCOL_VERSION,
        "request": schema_for!(Request),
        "response": schema_for!(Response),
        "results": {
            "hello": schema_for!(HelloResult),
            "daemon.status": schema_for!(DaemonStatus),
            "daemon.stop": schema_for!(Stopping),
            "send": schema_for!(SendResult),
        },
    })
}
