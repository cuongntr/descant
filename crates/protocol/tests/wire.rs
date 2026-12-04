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
        credential: Credential::new("ab"),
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
        credential: Credential::new("0123456789abcdef"),
        args: SendArgs {
            team: None,
            to: "lead".into(),
            client_id: "c".into(),
            body: MailText::new("the secret plan"),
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
