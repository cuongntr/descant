//! Enforcement through the control channel (FEAT-002/WP-007): every call resolved to its
//! participant from the credential and decided by the team's score, against the design's table
//! of the shipped scores (AC-007), with each refusal in the team's record.
//!
//! Workers are not started yet (WP-010), so the test writes them into the store with their
//! credentials before the daemon starts, as the daemon will when it starts one. The daemon runs
//! in this test binary, started again with `daemon_helper` selected.

#![allow(clippy::needless_pass_by_value, clippy::too_many_lines)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use descant_domain::ids::{ParticipantId, ParticipantKind, TeamId};
use descant_protocol::StateDir;
use descant_store::{RecordKind, Store};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const HELPER_ENV: &str = "DESCANT_TEST_DAEMON_STATE";

/// Not a test of its own: the daemon, when this binary is run by [`Daemon::start`].
#[test]
fn daemon_helper() {
    if let Some(root) = std::env::var_os(HELPER_ENV) {
        descant_daemon::run(&StateDir::at(root)).unwrap();
    }
}

struct Daemon {
    child: Child,
    state: StateDir,
}

impl Daemon {
    fn start(state: &StateDir) -> Self {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["daemon_helper", "--exact", "--test-threads=1"])
            .env(HELPER_ENV, state.root())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(state.socket()).is_err() {
            assert!(Instant::now() < deadline, "the daemon did not answer");
            std::thread::sleep(Duration::from_millis(20));
        }
        Self {
            child,
            state: StateDir::at(state.root()),
        }
    }

    fn connect(&self) -> Connection {
        let stream = UnixStream::connect(self.state.socket()).unwrap();
        let mut connection = Connection {
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
        };
        let hello = connection.call("hello", json!({"protocol": 1, "client": "test"}));
        assert!(hello.get("result").is_some(), "{hello}");
        connection
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Connection {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Connection {
    fn call(&mut self, method: &str, params: Value) -> Value {
        let line = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        self.writer
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
        let mut answer = String::new();
        self.reader.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap()
    }
}

/// What an answer says: `ok`, `not served` for a start the score allows, or the refusal code.
fn outcome(answer: &Value) -> String {
    if answer.get("result").is_some() {
        return "ok".into();
    }
    match answer["error"]["data"]["refusal"].as_str() {
        Some(code) => code.to_owned(),
        None if answer["error"]["code"] == -32601 => "not served".into(),
        None => panic!("{answer}"),
    }
}

/// A participant who can call: the Human in a named team, or a worker with its credential.
#[derive(Clone)]
struct Caller {
    id: ParticipantId,
    credential: String,
    /// The team to name: the Human's calls name it; a worker's need not.
    team: Option<String>,
}

impl Caller {
    fn params(&self, more: Value) -> Value {
        let mut params = json!({"credential": self.credential});
        if let Some(team) = &self.team {
            params["team"] = json!(team);
        }
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    }
}

/// The design's table ("Shipped scores"), written out again here so that it, not the score
/// files, is what the daemon is held to: `(score, founder, roles, messages, starts with their
/// at-most count)`.
type Table = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [(&'static str, &'static str)],
    &'static [(&'static str, &'static str, u32)],
);

const DESIGN: [Table; 4] = [
    (
        "slp",
        "supervisor",
        &["supervisor", "lead", "peer"],
        &[
            ("supervisor", "lead"),
            ("lead", "supervisor"),
            ("lead", "peer"),
            ("peer", "lead"),
            ("peer", "peer"),
        ],
        &[("supervisor", "lead", 1), ("lead", "peer", 4)],
    ),
    (
        "lead-peer",
        "lead",
        &["lead", "peer"],
        &[("lead", "peer"), ("peer", "lead"), ("peer", "peer")],
        &[("lead", "peer", 4)],
    ),
    (
        "council",
        "chair",
        &["chair", "member"],
        &[
            ("chair", "member"),
            ("member", "chair"),
            ("member", "member"),
        ],
        &[("chair", "member", 5)],
    ),
    (
        "advisor",
        "principal",
        &["principal", "advisor"],
        &[("principal", "advisor"), ("advisor", "principal")],
        &[("principal", "advisor", 1)],
    ),
];

fn hash(credential: &str) -> [u8; 32] {
    Sha256::digest(credential.as_bytes()).into()
}

/// A team founded from a shipped score with the Human in it, and `workers` holders per role.
struct Seeded {
    team: TeamId,
    name: String,
    callers: BTreeMap<&'static str, Vec<Caller>>,
}

fn seed(
    db: &mut Store,
    human: &str,
    name: &str,
    score: &str,
    founder: &'static str,
    workers: &[(&'static str, u32)],
) -> Seeded {
    let text = descant_score::SHIPPED
        .iter()
        .find(|(n, _)| *n == score)
        .unwrap()
        .1;
    let (team, human_id) = db.found_team(name, score, text, founder).unwrap();
    let mut callers: BTreeMap<&'static str, Vec<Caller>> = BTreeMap::new();
    callers.entry(founder).or_default().push(Caller {
        id: human_id,
        credential: human.to_owned(),
        team: Some(name.to_owned()),
    });
    for (role, count) in workers {
        for _ in 0..*count {
            let id = db
                .add_participant(team, role, ParticipantKind::Worker)
                .unwrap();
            let credential = format!("{name}-{role}-{}", id.get());
            db.set_credential_hash(id, &hash(&credential)).unwrap();
            callers.entry(role).or_default().push(Caller {
                id,
                credential,
                team: None,
            });
        }
    }
    Seeded {
        team,
        name: name.to_owned(),
        callers,
    }
}

fn refusals(store: &Store, team: TeamId) -> Vec<String> {
    store
        .records(team)
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == RecordKind::Refusal)
        .map(|r| r.detail)
        .collect()
}

#[test]
fn every_pair_of_roles_of_each_shipped_score_is_decided_as_the_design_says() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    // The first start writes the Human's credential; the workers are written while it is down.
    let mut daemon = Daemon::start(&state);
    let human = std::fs::read_to_string(state.human_credential())
        .unwrap()
        .trim()
        .to_owned();
    drop(daemon);

    let mut store = Store::open(&state.database()).unwrap();
    // `open`: two holders of each role that allows two, so that a role can message another
    // participant of its own; `full`: every role at its at-most count.
    let mut open = Vec::new();
    let mut full = Vec::new();
    for (score, founder, roles, _, starts) in DESIGN {
        let at_most = |role: &str| starts.iter().find(|s| s.1 == role).map_or(1, |s| s.2);
        let some: Vec<_> = roles
            .iter()
            .filter(|r| **r != founder)
            .map(|r| (*r, at_most(r).min(2)))
            .collect();
        let all: Vec<_> = roles
            .iter()
            .filter(|r| **r != founder)
            .map(|r| (*r, at_most(r)))
            .collect();
        open.push(seed(
            &mut store,
            &human,
            &format!("{score}-open"),
            score,
            founder,
            &some,
        ));
        full.push(seed(
            &mut store,
            &human,
            &format!("{score}-full"),
            score,
            founder,
            &all,
        ));
    }
    drop(store);
    daemon = Daemon::start(&state);
    let mut c = daemon.connect();

    let mut expected_refusals: BTreeMap<String, usize> = BTreeMap::new();
    for ((score, _, roles, messages, starts), team) in DESIGN.iter().zip(&open) {
        for from in *roles {
            let sender = &team.callers[from][0];
            for to in *roles {
                // Another holder of the role when there is one, so a send is never to oneself.
                let holders = &team.callers[to];
                let recipient = holders
                    .iter()
                    .find(|h| h.id != sender.id)
                    .unwrap_or(&holders[0]);
                let args = json!({"to": recipient.id.get().to_string(), "client_id": format!("{from}-{to}"), "body": "hello"});
                let got = outcome(&c.call("send", sender.params(args)));
                let want = if messages.contains(&(*from, *to)) {
                    "ok"
                } else {
                    "route_not_allowed"
                };
                assert_eq!(got, want, "{score}: {from} messages {to}");
                if want != "ok" {
                    *expected_refusals.entry(team.name.clone()).or_default() += 1;
                }
                let got = outcome(&c.call("start", sender.params(json!({"role": to}))));
                let allowed = starts.iter().find(|s| s.0 == *from && s.1 == *to);
                let want = match allowed {
                    None => "start_not_allowed",
                    Some(s) if team.callers[to].len() >= s.2 as usize => "limit_reached",
                    Some(_) => "not served",
                };
                assert_eq!(got, want, "{score}: {from} starts {to}");
                if want != "not served" {
                    *expected_refusals.entry(team.name.clone()).or_default() += 1;
                }
            }
        }
    }
    // Beyond each at-most count the score sets.
    for ((score, _, _, _, starts), team) in DESIGN.iter().zip(&full) {
        for (from, role, max) in *starts {
            let caller = &team.callers[from][0];
            let answer = c.call("start", caller.params(json!({"role": role})));
            assert_eq!(
                outcome(&answer),
                "limit_reached",
                "{score}: {from} starts {role}"
            );
            let message = answer["error"]["message"].as_str().unwrap();
            assert!(
                message.contains(&format!("its {max} participant")),
                "{message}"
            );
            *expected_refusals.entry(team.name.clone()).or_default() += 1;
        }
    }
    drop(c);
    drop(daemon);

    let store = Store::open(&state.database()).unwrap();
    for team in open.iter().chain(&full) {
        let said = refusals(&store, team.team);
        assert_eq!(
            said.len(),
            expected_refusals.get(&team.name).copied().unwrap_or(0),
            "{}: {said:#?}",
            team.name
        );
        assert!(
            said.iter().all(|d| !d.contains("hello")),
            "no mail text in the record"
        );
    }
}

#[test]
fn a_call_is_its_credentials_participant_and_no_one_elses() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    let daemon = Daemon::start(&state);
    let human = std::fs::read_to_string(state.human_credential())
        .unwrap()
        .trim()
        .to_owned();
    drop(daemon);
    let mut store = Store::open(&state.database()).unwrap();
    let pair = seed(
        &mut store,
        &human,
        "pair",
        "lead-peer",
        "lead",
        &[("peer", 2)],
    );
    let other = seed(
        &mut store,
        &human,
        "other",
        "advisor",
        "principal",
        &[("advisor", 1)],
    );
    drop(store);
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let peer = &pair.callers["peer"][0];
    let send = |to: &str, client: &str| json!({"to": to, "client_id": client, "body": "hi"});

    // No credential, a wrong one, an empty one.
    for credential in [None, Some("0".repeat(64)), Some(String::new())] {
        let mut params = send("lead", "x");
        if let Some(credential) = credential {
            params["credential"] = json!(credential);
        }
        assert_eq!(outcome(&c.call("send", params)), "not_registered");
    }
    // A worker's calls are in its own team: naming it is allowed, naming another is not.
    assert_eq!(
        outcome(&c.call("send", peer.params(send("lead", "a")))),
        "ok"
    );
    let mut named = peer.params(send("lead", "b"));
    named["team"] = json!("pair");
    assert_eq!(outcome(&c.call("send", named)), "ok");
    named = peer.params(send("lead", "c"));
    named["team"] = json!("other");
    assert_eq!(outcome(&c.call("send", named)), "not_a_member");
    // The other team's participants are not its recipients.
    let advisor = other.callers["advisor"][0].id.get().to_string();
    assert_eq!(
        outcome(&c.call("send", peer.params(send(&advisor, "d")))),
        "unknown_recipient"
    );
    // A role with two holders is ambiguous; a role with none, unknown.
    let lead = &pair.callers["lead"][0];
    assert_eq!(
        outcome(&c.call("send", lead.params(send("peer", "e")))),
        "ambiguous_recipient"
    );
    // The Human is in two teams: it must name one, and only one of its own.
    let mut unnamed = lead.clone();
    unnamed.team = None;
    assert_eq!(
        outcome(&c.call("send", unnamed.params(send("peer", "f")))),
        "not_a_member"
    );
    unnamed.team = Some("nowhere".into());
    assert_eq!(
        outcome(&c.call("send", unnamed.params(send("peer", "g")))),
        "not_a_member"
    );
    // A worker may not call the Human's methods.
    for method in ["daemon.status", "daemon.stop"] {
        let answer = c.call(method, json!({"credential": peer.credential}));
        assert_eq!(outcome(&answer), "not_registered", "{method}");
    }
    let found = json!({"credential": peer.credential, "score": "slp",
        "score_text": descant_score::SHIPPED[0].1});
    assert_eq!(outcome(&c.call("team.found", found)), "not_registered");
    // A client identifier used again: the same mail is repeated, another is refused.
    let again = c.call("send", peer.params(send("lead", "a")));
    assert_eq!(again["result"]["repeated"], true, "{again}");
    let reused = c.call(
        "send",
        peer.params(json!({"to": "lead", "client_id": "a", "body": "other"})),
    );
    assert_eq!(outcome(&reused), "client_id_reused");
    // What the caller writes may be anything, a secret included: the record keeps none of it.
    let secret = "s3cret-0123456789abcdef";
    for (method, args) in [
        ("send", json!({"to": secret, "client_id": "h", "body": "x"})),
        ("start", json!({"role": secret})),
        (
            "send",
            json!({"to": "lead", "client_id": "a", "body": secret}),
        ),
    ] {
        c.call(method, peer.params(args));
    }
    let reused = c.call(
        "send",
        peer.params(json!({"to": "lead", "client_id": secret, "body": "1"})),
    );
    assert_eq!(outcome(&reused), "ok");
    let reused = c.call(
        "send",
        peer.params(json!({"to": "lead", "client_id": secret, "body": "2"})),
    );
    assert_eq!(outcome(&reused), "client_id_reused");
    drop(c);
    drop(daemon);

    let store = Store::open(&state.database()).unwrap();
    let said = refusals(&store, pair.team);
    assert!(said.iter().all(|d| !d.contains("s3cret")), "{said:#?}");
    let said: Vec<String> = said.into_iter().take(3).collect();
    let codes: Vec<&str> = said.iter().map(|d| d.split(':').next().unwrap()).collect();
    // Refusals made within the team; those that never reached one (no credential, another
    // team, a Human's method) have no team to record them in.
    assert_eq!(
        codes,
        [
            "unknown_recipient",
            "ambiguous_recipient",
            "client_id_reused"
        ],
        "{said:#?}"
    );
    assert!(
        said.iter()
            .all(|d| !d.contains("other") || d.contains("client id"))
    );
    let _ = other;
}

#[test]
fn the_team_limit_counts_every_participant() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let human = std::fs::read_to_string(state.human_credential())
        .unwrap()
        .trim()
        .to_owned();
    let text = "descant_score = 1\nfounder = \"lead\"\n[limits]\nmax_participants = 2\n\
                [roles.lead]\nmay_start = [\"peer\"]\n[roles.peer]\nmax_instances = 3\n";
    let found = c.call(
        "team.found",
        json!({"credential": human, "score": "small", "score_text": text}),
    );
    assert_eq!(found["result"]["team"], "small", "{found}");
    drop(c);
    drop(daemon);
    let mut store = Store::open(&state.database()).unwrap();
    let team = store.teams().unwrap()[0].id;
    let starts = |c: &mut Connection| {
        outcome(&c.call("start", json!({"credential": human, "role": "peer"})))
    };
    drop(store);
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    assert_eq!(starts(&mut c), "not served");
    drop(c);
    drop(daemon);
    store = Store::open(&state.database()).unwrap();
    store
        .add_participant(team, "peer", ParticipantKind::Worker)
        .unwrap();
    drop(store);
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let answer = c.call("start", json!({"credential": human, "role": "peer"}));
    assert_eq!(outcome(&answer), "limit_reached", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("the team has 2 participants"),
        "{answer}"
    );
}
