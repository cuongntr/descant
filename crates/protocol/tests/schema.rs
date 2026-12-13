//! The committed schema equals the one generated from the types (D-007), and it is a schema a
//! consumer can use. To accept a change, run
//! `DESCANT_BLESS=1 cargo test -p descant-protocol --test schema` and commit the file.

use std::path::Path;

use descant_protocol::{Call, Refusal};
use serde_json::Value;

#[test]
fn the_committed_schema_is_generated_from_the_types() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/control.schema.json");
    let generated =
        serde_json::to_string_pretty(&descant_protocol::schema::document()).unwrap() + "\n";
    if std::env::var_os("DESCANT_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &generated).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == generated,
        "schema/control.schema.json differs from the types; regenerate it with \
         DESCANT_BLESS=1 cargo test -p descant-protocol --test schema"
    );
}

fn refs<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                match (key.as_str(), inner) {
                    ("$ref", Value::String(target)) => found.push(target),
                    _ => refs(inner, found),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|inner| refs(inner, found)),
        _ => {}
    }
}

#[test]
fn every_reference_resolves_in_the_document() {
    let document = descant_protocol::schema::document();
    let mut found = Vec::new();
    refs(&document, &mut found);
    assert_ne!(found.len(), 0, "the schema has references to check");
    for target in found {
        let pointer = target.strip_prefix('#').expect("a local reference");
        assert!(
            document.pointer(pointer).is_some(),
            "{target} does not resolve"
        );
    }
}

#[test]
fn every_method_has_a_result_and_every_refusal_is_listed() {
    let document = descant_protocol::schema::document();
    let results = document["x-results"].as_object().unwrap();
    let text = document.to_string();
    for method in [
        "hello",
        "daemon.status",
        "daemon.stop",
        "health",
        "team.found",
        "send",
        "start",
        "stop",
        "retry",
        "team.describe",
        "inbox",
        "team.close",
        "status",
        "view",
        "session.register",
        "session.end",
        "team.attend",
        "session.turn_start",
        "session.turn_end",
        "session.wait",
        "session.fault",
        "create_assignment",
        "dispatch",
        "assignments",
        "ask",
        "answer",
        "hand_back",
        "verify",
        "decide",
        "abandon",
        "reclaim",
        "verification.log",
    ] {
        assert!(results.contains_key(method), "{method}");
        assert!(
            text.contains(&format!("\"{method}\"")),
            "{method} is not a request"
        );
    }
    for refusal in Refusal::ALL {
        assert!(
            text.contains(&format!("\"{}\"", refusal.code())),
            "{refusal:?}"
        );
    }
    // The list above names every method: a new one makes this match fail to compile.
    let _ = |call: Call| match call {
        Call::Hello(_)
        | Call::DaemonStatus(_)
        | Call::DaemonStop(_)
        | Call::Health(_)
        | Call::TeamFound(_)
        | Call::Send(_)
        | Call::Start(_)
        | Call::Stop(_)
        | Call::Retry(_)
        | Call::TeamDescribe(_)
        | Call::Inbox(_)
        | Call::TeamClose(_)
        | Call::Status(_)
        | Call::View(_)
        | Call::SessionRegister(_)
        | Call::SessionEnd(_)
        | Call::TeamAttend(_)
        | Call::SessionTurnStart(_)
        | Call::SessionTurnEnd(_)
        | Call::SessionWait(_)
        | Call::SessionFault(_)
        | Call::CreateAssignment(_)
        | Call::Dispatch(_)
        | Call::Assignments(_)
        | Call::Ask(_)
        | Call::Answer(_)
        | Call::HandBack(_)
        | Call::Verify(_)
        | Call::Decide(_)
        | Call::Abandon(_)
        | Call::Reclaim(_)
        | Call::VerificationLog(_) => {}
    };
}
