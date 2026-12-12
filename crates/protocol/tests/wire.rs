//! What a request and a response look like on the wire.

use descant_protocol::{
    Authenticated, Call, Credential, Hello, JsonRpc, MailText, NoArgs, Refusal, Request, Response,
    SendArgs,
};
use serde_json::json;

#[test]
fn a_hello_is_a_json_rpc_request() {
    let request = Request {
        jsonrpc: JsonRpc::V2,
        id: 1,
        call: Call::Hello(Hello {
            protocol: 1,
            client: "test".into(),
        }),
    };
    let wire = serde_json::to_value(&request).unwrap();
    assert_eq!(
        wire,
        json!({"jsonrpc": "2.0", "id": 1, "method": "hello", "params": {"protocol": 1, "client": "test"}})
    );
    assert_eq!(serde_json::from_value::<Request>(wire).unwrap(), request);
}

#[test]
fn the_credential_rides_in_the_params() {
    let call = Call::DaemonStatus(Authenticated {
        credential: Some(Credential::new("ab")),
        session: None,
        args: NoArgs {},
    });
    let wire = serde_json::to_value(Request {
        jsonrpc: JsonRpc::V2,
        id: 2,
        call,
    })
    .unwrap();
    assert_eq!(wire["method"], "daemon.status");
    assert_eq!(wire["params"], json!({"credential": "ab"}));
}

#[test]
fn a_refusal_carries_its_stable_code() {
    let wire =
        serde_json::to_value(Response::refused(Some(3), Refusal::VersionMismatch, "x")).unwrap();
    assert_eq!(wire["error"]["code"], -32000);
    assert_eq!(
        wire["error"]["data"]["refusal"],
        Refusal::VersionMismatch.code()
    );
}

#[test]
fn secrets_never_show_in_debug_output() {
    let args = Authenticated {
        credential: Some(Credential::new("0123456789abcdef")),
        session: None,
        args: SendArgs {
            team: None,
            to: "lead".into(),
            client_id: "c".into(),
            body: MailText::new("the secret plan"),
            kind: None,
            reply_to: None,
        },
    };
    let shown = format!("{args:?}");
    assert!(
        !shown.contains("0123456789abcdef") && !shown.contains("secret plan"),
        "{shown}"
    );
}

#[test]
fn every_refusal_code_is_its_wire_name() {
    for refusal in Refusal::ALL {
        assert_eq!(serde_json::to_value(refusal).unwrap(), refusal.code());
    }
}

#[test]
fn a_fault_carries_no_refusal() {
    let fault = Response::fault(None, descant_protocol::rpc_error::PARSE, "x");
    let wire = serde_json::to_value(fault).unwrap();
    assert_eq!(wire["error"]["code"], -32700);
    assert!(wire["error"].get("data").is_none());
    assert!(wire["id"].is_null());
}

#[test]
fn a_call_may_come_without_a_credential_and_is_then_no_ones() {
    let request: Request = serde_json::from_value(json!({"jsonrpc": "2.0", "id": 4,
        "method": "start", "params": {"role": "peer"}}))
    .unwrap();
    assert_eq!(request.call.caller(), descant_protocol::Caller::Nobody);
    assert_eq!(
        request.call.action(),
        descant_domain::authorize::Action::Team {
            team: None,
            action: descant_domain::authorize::TeamAction::Start { role: "peer" },
        }
    );
}

#[test]
fn a_session_calls_instead_of_a_credential_and_never_with_one() {
    let session = json!({"key": "k", "agent": "claude-code", "session_id": "abc",
        "process": 4242, "directory": "/work"});
    let request: Request = serde_json::from_value(json!({"jsonrpc": "2.0", "id": 5,
        "method": "team.attend", "params": {"session": session, "team": "lead-peer"}}))
    .unwrap();
    let descant_protocol::Caller::Session(caller) = request.call.caller() else {
        panic!("{:?}", request.call.caller())
    };
    assert_eq!(caller.agent, descant_protocol::SessionAgent::ClaudeCode);
    assert_eq!(caller.session_id.as_deref(), Some("abc"));
    assert_eq!(caller.process, Some(4242));
    assert_eq!(format!("{:?}", caller.key), "Credential(..)");
    let both: Request = serde_json::from_value(json!({"jsonrpc": "2.0", "id": 6,
        "method": "send", "params": {"session": session, "credential": "c", "to": "peer",
        "client_id": "x", "body": "b"}}))
    .unwrap();
    assert_eq!(both.call.caller(), descant_protocol::Caller::Nobody);
}
