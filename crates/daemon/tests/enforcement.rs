//! Enforcement through the control channel (FEAT-002/WP-007): every call resolved to its
//! participant from the credential and decided by the team's score, against the design's table
//! of the shipped scores (AC-007), with each refusal in the team's record.
//!
//! The workers who call are written into the store with their credentials before the daemon
//! starts, so that every role can be a caller at once, at any count; a start the score allows
//! starts a stand-in worker (`common`), which then counts against its role's limit. The daemon
//! runs in this test binary.

#![allow(clippy::too_many_lines)]

use std::collections::BTreeMap;

use descant_domain::ids::{ParticipantId, ParticipantKind, TeamId};
use descant_protocol::StateDir;
use descant_store::{RecordKind, Store};
use serde_json::{Value, json};

mod common;

use common::{Connection, Daemon, hash};

/// Not a test of its own: the daemon, when this binary is run by [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

/// What an answer says: `ok`, or the refusal code.
fn outcome(answer: &Value) -> String {
    if answer.get("result").is_some() {
        return "ok".into();
    }
    match answer["error"]["data"]["refusal"].as_str() {
        Some(code) => code.to_owned(),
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
    /// `args` with this caller's credential, and its team when it names one.
    fn params(&self, mut args: Value) -> Value {
        args["credential"] = json!(self.credential);
        if let Some(team) = &self.team {
            args["team"] = json!(team);
        }
        args
    }
}

/// One row of the design's table ("Shipped scores"), written out again here so that it, not
/// the score files, is what the daemon is held to.
struct ShippedScore {
    score: &'static str,
    founder: &'static str,
    roles: &'static [&'static str],
    /// Every `(from, to)` the score lets message.
    messages: &'static [(&'static str, &'static str)],
    starts: &'static [Start],
}

/// A start the score allows, with the role's at-most count.
struct Start {
    from: &'static str,
    role: &'static str,
    max: u32,
}

const DESIGN: [ShippedScore; 4] = [
    ShippedScore {
        score: "slp",
        founder: "supervisor",
        roles: &["supervisor", "lead", "peer"],
        messages: &[
            ("supervisor", "lead"),
            ("lead", "supervisor"),
            ("lead", "peer"),
            ("peer", "lead"),
            ("peer", "peer"),
        ],
        starts: &[
            Start {
                from: "supervisor",
                role: "lead",
                max: 1,
            },
            Start {
                from: "lead",
                role: "peer",
                max: 4,
            },
        ],
    },
    ShippedScore {
        score: "lead-peer",
        founder: "lead",
        roles: &["lead", "peer"],
        messages: &[("lead", "peer"), ("peer", "lead"), ("peer", "peer")],
        starts: &[Start {
            from: "lead",
            role: "peer",
            max: 4,
        }],
    },
    ShippedScore {
        score: "council",
        founder: "chair",
        roles: &["chair", "member"],
        messages: &[
            ("chair", "member"),
            ("member", "chair"),
            ("member", "member"),
        ],
        starts: &[Start {
            from: "chair",
            role: "member",
            max: 5,
        }],
    },
    ShippedScore {
        score: "advisor",
        founder: "principal",
        roles: &["principal", "advisor"],
        messages: &[("principal", "advisor"), ("advisor", "principal")],
        starts: &[Start {
            from: "principal",
            role: "advisor",
            max: 1,
        }],
    },
];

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
    let (team, human_id) = common::found_shipped(db, name, score, founder);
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
    // The workers are written while it runs: a daemon that starts takes every worker's
    // credential away, since no worker runs before it starts one.
    let daemon = Daemon::start(&state);
    let human = daemon.human_credential();

    let mut store = Store::open(&state.database()).unwrap();
    // `open`: two holders of each role that allows two, so that a role can message another
    // participant of its own; `full`: every role at its at-most count.
    let mut open = Vec::new();
    let mut full = Vec::new();
    for ShippedScore {
        score,
        founder,
        roles,
        starts,
        ..
    } in DESIGN
    {
        let at_most = |role: &str| starts.iter().find(|s| s.role == role).map_or(1, |s| s.max);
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
    let mut c = daemon.connect();

    let mut expected_refusals: BTreeMap<String, usize> = BTreeMap::new();
    for (row, team) in DESIGN.iter().zip(&open) {
        // Each role's participants, those started here included: a started worker counts.
        let mut held: BTreeMap<&str, usize> = team
            .callers
            .iter()
            .map(|(role, c)| (*role, c.len()))
            .collect();
        let ShippedScore {
            score,
            roles,
            messages,
            starts,
            ..
        } = row;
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
                let got = outcome(&c.call("send", &sender.params(args)));
                let want = if messages.contains(&(*from, *to)) {
                    "ok"
                } else {
                    "route_not_allowed"
                };
                assert_eq!(got, want, "{score}: {from} messages {to}");
                if want != "ok" {
                    *expected_refusals.entry(team.name.clone()).or_default() += 1;
                }
                let got = outcome(&c.call("start", &sender.params(json!({"role": to}))));
                let allowed = starts.iter().find(|s| s.from == *from && s.role == *to);
                let want = match allowed {
                    None => "start_not_allowed",
                    Some(s) if held[to] >= s.max as usize => "limit_reached",
                    // Every shipped score sets eight as the team's limit.
                    Some(_) if held.values().sum::<usize>() >= 8 => "limit_reached",
                    Some(_) => "ok",
                };
                assert_eq!(got, want, "{score}: {from} starts {to}");
                if want == "ok" {
                    *held.get_mut(to).unwrap() += 1;
                } else {
                    *expected_refusals.entry(team.name.clone()).or_default() += 1;
                }
            }
        }
    }
    // Beyond each at-most count the score sets.
    for (row, team) in DESIGN.iter().zip(&full) {
        for Start { from, role, max } in row.starts {
            let caller = &team.callers[from][0];
            let answer = c.call("start", &caller.params(json!({"role": role})));
            assert_eq!(
                outcome(&answer),
                "limit_reached",
                "{}: {from} starts {role}",
                row.score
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
    let human = daemon.human_credential();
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
    let mut c = daemon.connect();
    let peer = &pair.callers["peer"][0];
    let send = |to: &str, client: &str| json!({"to": to, "client_id": client, "body": "hi"});

    // No credential, a wrong one, an empty one.
    for credential in [None, Some("0".repeat(64)), Some(String::new())] {
        let mut params = send("lead", "x");
        if let Some(credential) = credential {
            params["credential"] = json!(credential);
        }
        assert_eq!(outcome(&c.call("send", &params)), "not_registered");
    }
    // A worker's calls are in its own team: naming it is allowed, naming another is not.
    assert_eq!(
        outcome(&c.call("send", &peer.params(send("lead", "a")))),
        "ok"
    );
    let mut named = peer.params(send("lead", "b"));
    named["team"] = json!("pair");
    assert_eq!(outcome(&c.call("send", &named)), "ok");
    named = peer.params(send("lead", "c"));
    named["team"] = json!("other");
    assert_eq!(outcome(&c.call("send", &named)), "not_a_member");
    // The other team's participants are not its recipients.
    let advisor = other.callers["advisor"][0].id.get().to_string();
    assert_eq!(
        outcome(&c.call("send", &peer.params(send(&advisor, "d")))),
        "unknown_recipient"
    );
    // A role with two holders is ambiguous; a role with none, unknown.
    let lead = &pair.callers["lead"][0];
    assert_eq!(
        outcome(&c.call("send", &lead.params(send("peer", "e")))),
        "ambiguous_recipient"
    );
    // The Human is in two teams: it must name one, and only one of its own.
    let mut unnamed = lead.clone();
    unnamed.team = None;
    assert_eq!(
        outcome(&c.call("send", &unnamed.params(send("peer", "f")))),
        "not_a_member"
    );
    unnamed.team = Some("nowhere".into());
    assert_eq!(
        outcome(&c.call("send", &unnamed.params(send("peer", "g")))),
        "not_a_member"
    );
    // A worker may not call the Human's methods.
    for method in ["daemon.status", "daemon.stop"] {
        let answer = c.call(method, &json!({"credential": peer.credential}));
        assert_eq!(outcome(&answer), "not_registered", "{method}");
    }
    let found = json!({"credential": peer.credential, "score": "slp",
        "score_text": descant_score::SHIPPED[0].1, "directory": "/"});
    assert_eq!(outcome(&c.call("team.found", &found)), "not_registered");
    // A client identifier used again: the same mail is repeated, another is refused.
    let again = c.call("send", &peer.params(send("lead", "a")));
    assert_eq!(again["result"]["repeated"], true, "{again}");
    let reused = c.call(
        "send",
        &peer.params(json!({"to": "lead", "client_id": "a", "body": "other"})),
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
        c.call(method, &peer.params(args));
    }
    let reused = c.call(
        "send",
        &peer.params(json!({"to": "lead", "client_id": secret, "body": "1"})),
    );
    assert_eq!(outcome(&reused), "ok");
    let reused = c.call(
        "send",
        &peer.params(json!({"to": "lead", "client_id": secret, "body": "2"})),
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
    let human = daemon.human_credential();
    let text = "descant_score = 1\nfounder = \"lead\"\n[limits]\nmax_participants = 2\n\
                [roles.lead]\nmay_start = [\"peer\"]\n[roles.peer]\nmax_instances = 3\n";
    let found = c.call(
        "team.found",
        &json!({"credential": human, "score": "small", "score_text": text, "directory": "/"}),
    );
    assert_eq!(found["result"]["team"], "small", "{found}");
    let starts = |c: &mut Connection| {
        outcome(&c.call("start", &json!({"credential": human, "role": "peer"})))
    };
    // The Human and one worker: the second worker would be the third participant.
    assert_eq!(starts(&mut c), "ok");
    let answer = c.call("start", &json!({"credential": human, "role": "peer"}));
    assert_eq!(outcome(&answer), "limit_reached", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("the team has 2 participants"),
        "{answer}"
    );
}

/// A score with work rules, shipped in no release: a lead that coordinates, peers that write.
const WORK_SCORE: &str = r#"descant_score = 1
founder = "lead"

[roles.lead]
may_message = ["peer"]
may_start = ["peer"]
work = ["create", "dispatch", "answer", "decide"]

[roles.peer]
may_message = ["lead", "peer"]
work = ["write"]
isolation = "worktree"
"#;

#[test]
fn ac_022_kinds_and_replies_are_enforced_from_the_teams_score_and_shown() {
    assert!(descant_score::check(WORK_SCORE).is_ok());
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    let daemon = Daemon::start(&state);
    let human = daemon.human_credential();
    let mut store = Store::open(&state.database()).unwrap();
    let talk = seed(
        &mut store,
        &human,
        "talk",
        "lead-peer",
        "lead",
        &[("peer", 2)],
    );
    let (work, work_human) = store
        .found_team("work", "work", WORK_SCORE, "lead", "/")
        .unwrap();
    let work_peer = store
        .add_participant(work, "peer", ParticipantKind::Worker)
        .unwrap();
    store
        .set_credential_hash(work_peer, &hash("work-peer"))
        .unwrap();
    drop(store);
    let worker = Caller {
        id: work_peer,
        credential: "work-peer".into(),
        team: None,
    };
    let _ = work_human;
    let mut c = daemon.connect();
    let lead = &talk.callers["lead"][0];
    let peer = &talk.callers["peer"][0];
    let other_peer = &talk.callers["peer"][1];
    let mail = |to: &str, client: &str, kind: Option<&str>, reply_to: Option<u64>| {
        let mut args = json!({"to": to, "client_id": client, "body": "x"});
        if let Some(kind) = kind {
            args["kind"] = json!(kind);
        }
        if let Some(reply_to) = reply_to {
            args["reply_to"] = json!(reply_to);
        }
        args
    };

    // Kinds: in a conversation-only team every kind but `alert` is a label; with work rules,
    // the kinds of work notices are reserved too.
    for (kind, in_talk, in_work) in [
        ("task", "ok", "kind_reserved"),
        ("handback", "ok", "kind_reserved"),
        ("rework", "ok", "kind_reserved"),
        ("ask", "ok", "ok"),
        ("note", "ok", "ok"),
        ("alert", "kind_reserved", "kind_reserved"),
    ] {
        let client = format!("k-{kind}");
        let talked = c.call(
            "send",
            &peer.params(mail("lead", &client, Some(kind), None)),
        );
        assert_eq!(outcome(&talked), in_talk, "{kind}: {talked}");
        let with_rules = c.call(
            "send",
            &worker.params(mail("lead", &client, Some(kind), None)),
        );
        assert_eq!(outcome(&with_rules), in_work, "{kind}: {with_rules}");
    }
    let unknown = c.call(
        "send",
        &peer.params(mail("lead", "k-x", Some("memo"), None)),
    );
    assert!(unknown.get("error").is_some(), "{unknown}");

    // Replies: to a mail the sender received, yes; to a missing one, another team's, or one
    // between others, `unknown_mail` alike.
    let given = c.call(
        "send",
        &lead.params(mail(&peer.id.get().to_string(), "g", None, None)),
    );
    let given = given["result"]["mail"].as_u64().unwrap();
    let between = c.call(
        "send",
        &other_peer.params(mail("lead", "b", Some("note"), None)),
    );
    let between = between["result"]["mail"].as_u64().unwrap();
    let elsewhere = c.call("send", &worker.params(mail("lead", "e", None, None)));
    let elsewhere = elsewhere["result"]["mail"].as_u64().unwrap();
    for (named, expected) in [
        (given, "ok"),
        (between, "unknown_mail"),
        (elsewhere, "unknown_mail"),
        (elsewhere + 1000, "unknown_mail"),
    ] {
        let client = format!("r-{named}");
        let answer = c.call(
            "send",
            &peer.params(mail("lead", &client, Some("ask"), Some(named))),
        );
        assert_eq!(outcome(&answer), expected, "reply to {named}: {answer}");
        if expected != "ok" {
            let message = answer["error"]["message"].as_str().unwrap();
            assert!(
                message.contains(&format!("mail {named} is not one")),
                "{message}"
            );
        }
    }
    // The same client id with another kind is another mail.
    let changed = c.call(
        "send",
        &peer.params(mail(
            "lead",
            &format!("r-{given}"),
            Some("note"),
            Some(given),
        )),
    );
    assert_eq!(outcome(&changed), "client_id_reused");

    // Shown in `inbox` and `status`, left out when unset.
    let inbox = c.call("inbox", &json!({"credential": human}));
    let mails = inbox["result"]["mails"].as_array().unwrap();
    let replied = mails
        .iter()
        .find(|m| m.get("reply_to").is_some())
        .unwrap_or_else(|| panic!("{inbox}"));
    assert_eq!(replied["kind"], "ask");
    assert_eq!(replied["reply_to"], given);
    let plain = mails
        .iter()
        .find(|m| m["team"] == "work" && m.get("kind").is_none())
        .unwrap_or_else(|| panic!("{inbox}"));
    assert!(plain.get("reply_to").is_none(), "{plain}");
    let status = c.call("status", &json!({"credential": human}));
    let shown = status["result"]["teams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "talk")
        .unwrap()["mail"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m.get("reply_to").is_some())
        .unwrap_or_else(|| panic!("{status}"))
        .clone();
    assert_eq!(
        (&shown["kind"], &shown["reply_to"]),
        (&json!("ask"), &json!(given))
    );
    drop(c);
    drop(daemon);

    let store = Store::open(&state.database()).unwrap();
    let codes: Vec<String> = refusals(&store, work)
        .iter()
        .map(|d| d.split(':').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        codes.iter().filter(|c| *c == "kind_reserved").count(),
        4,
        "{codes:?}"
    );
}

#[test]
fn ac_021_the_daemon_checks_the_cards_again_and_keeps_those_the_score_names() {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::at(dir.path().join("state"));
    let daemon = Daemon::start(&state);
    let human = daemon.human_credential();
    let mut c = daemon.connect();
    let text = descant_score::shipped("lead-peer").unwrap();
    let found = |prompts: Value, name: &str| {
        json!({"credential": human, "score": "lead-peer", "score_text": text,
               "prompts": prompts, "directory": "/", "name": name})
    };
    // A card over the limit, which a client could send whatever it checked: refused.
    let mut big = common::shipped_prompts("lead-peer");
    big["cards/lead-peer/lead.md"] = json!("x".repeat(descant_score::MAX_CARD + 1));
    let refused = c.call("team.found", &found(big, "big"));
    let message = refused["error"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("{refused}"));
    assert!(message.contains("role `lead`"), "{message}");
    // A missing one: refused too.
    let mut missing = common::shipped_prompts("lead-peer");
    missing
        .as_object_mut()
        .unwrap()
        .remove("cards/lead-peer/peer.md");
    let refused = c.call("team.found", &found(missing, "missing"));
    assert!(refused.get("error").is_some(), "{refused}");
    // The shipped cards and a file the score does not name: founded, that file not kept.
    let mut extra = common::shipped_prompts("lead-peer");
    extra["other.md"] = json!("not named");
    let founded = c.call("team.found", &found(extra, "crew"));
    assert_eq!(founded["result"]["team"], "crew", "{founded}");
    drop(c);
    drop(daemon);

    let store = Store::open(&state.database()).unwrap();
    let crew = store
        .teams()
        .unwrap()
        .into_iter()
        .find(|t| t.name == "crew")
        .unwrap();
    let kept: Value = serde_json::from_str(&store.team_prompts(crew.id).unwrap().unwrap()).unwrap();
    assert_eq!(kept, common::shipped_prompts("lead-peer"));
    assert_eq!(
        store.teams().unwrap().len(),
        1,
        "nothing of the refused teams is kept"
    );
    drop(store);
    // A daemon started again decides the team's calls from its score and its cards.
    let daemon = Daemon::start(&state);
    let mut c = daemon.connect();
    let status = c.call("status", &json!({"credential": daemon.human_credential()}));
    assert!(status.get("result").is_some(), "{status}");
    let health = c.call("health", &json!({"credential": daemon.human_credential()}));
    assert!(!health.to_string().contains("no longer checks"), "{health}");
}
