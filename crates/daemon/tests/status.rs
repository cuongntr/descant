//! `status`, the waiting view and `team.close` on the control channel (FEAT-002/WP-014).
//!
//! AC-012: for each fault of the product's matrix as it applies to workers, `status` names the
//! mail or the worker, the reason and the party who must act within 60 seconds. AC-014: each
//! worker's isolation level. AC-021: with 100,000 recorded mails, `status` answers within 500 ms
//! and a restarted daemon within 10 seconds. A closed team takes no call, keeps its record and
//! mail, and leaves `health` passing. `view` (FEAT-002/WP-018, AC-015) adds each open team's
//! latest 50 mails in every state, and pages back through older ones. The workers are the
//! stand-ins of `common`.

#![allow(clippy::too_many_lines)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use descant_domain::ids::{MailId, ParticipantId};
use descant_domain::mail::MailState;
use descant_protocol::StateDir;
use descant_store::{RecordKind, Store};
use serde_json::{Value, json};

mod common;

use common::{Connection, Daemon, alive, eventually, plan_roles, release, started};

/// Not a test of its own: the daemon, or a stand-in worker, when this binary is run by
/// [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

/// The Human leads; peers may start peers.
const SCORE: &str = "descant_score = 1\nfounder = \"lead\"\n\
    [roles.lead]\nmay_message = [\"peer\"]\nmay_start = [\"peer\"]\n\
    [roles.peer]\nmax_instances = 5\nmay_message = [\"lead\"]\nmay_start = [\"peer\"]\n";

/// What the view must show within, after a fault (AC-012).
const WITHIN: Duration = Duration::from_secs(60);

/// A state directory and a project directory for teams to run in.
struct World {
    _dir: tempfile::TempDir,
    state: StateDir,
    project: PathBuf,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::at(dir.path().join("state"));
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        Self {
            state,
            project: project.canonicalize().unwrap(),
            _dir: dir,
        }
    }

    fn store(&self) -> Store {
        Store::open(&self.state.database()).unwrap()
    }

    fn mail_state(&self, mail: u64) -> MailState {
        self.store()
            .mail(MailId::new(mail))
            .unwrap()
            .unwrap()
            .row()
            .state
    }
}

impl Drop for World {
    /// A failed test shows what the daemon and its workers reported.
    fn drop(&mut self) {
        if std::thread::panicking() {
            let log = common::beside(&self.state).join("daemon.log");
            let text = std::fs::read_to_string(log).unwrap_or_default();
            let tail: Vec<&str> = text.lines().rev().take(30).collect();
            eprintln!("daemon.log, last lines:");
            for line in tail.into_iter().rev() {
                eprintln!("  {line}");
            }
        }
    }
}

/// The Human's calls.
struct Human {
    credential: String,
}

impl Human {
    fn of(daemon: &Daemon) -> Self {
        Self {
            credential: daemon.human_credential(),
        }
    }

    fn call(&self, c: &mut Connection, method: &str, mut args: Value) -> Value {
        args["credential"] = json!(self.credential);
        c.call(method, &args)
    }

    fn found(&self, c: &mut Connection, team: &str, project: &std::path::Path) {
        let answer = self.call(
            c,
            "team.found",
            json!({"score": "crew", "score_text": SCORE, "directory": project, "name": team}),
        );
        assert_eq!(answer["result"]["team"], team, "{answer}");
    }

    fn start(&self, c: &mut Connection, team: &str, role: &str) -> u64 {
        let answer = self.call(c, "start", json!({"team": team, "role": role}));
        // AC-014: the start names the worker's isolation level.
        assert_eq!(answer["result"]["isolation"], "none", "{answer}");
        answer["result"]["participant"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }

    fn send(&self, c: &mut Connection, team: &str, to: u64, client_id: &str, body: &str) -> u64 {
        let args =
            json!({"team": team, "to": to.to_string(), "client_id": client_id, "body": body});
        let answer = self.call(c, "send", args);
        answer["result"]["mail"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}"))
    }

    /// The team named `team` in `status`.
    fn status(&self, c: &mut Connection, team: &str) -> Value {
        let answer = self.call(c, "status", json!({}));
        answer["result"]["teams"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .find(|t| t["name"] == team)
            .cloned()
            .unwrap_or_else(|| panic!("no team {team}: {answer}"))
    }

    /// Polls `status` until `team` is as `ready` says, and gives it; fails past [`WITHIN`]
    /// from `since`.
    fn wait_status(
        &self,
        c: &mut Connection,
        team: &str,
        since: Instant,
        what: &str,
        ready: impl Fn(&Value) -> bool,
    ) -> Value {
        loop {
            let status = self.status(c, team);
            let shown = ready(&status);
            assert!(
                since.elapsed() < WITHIN,
                "not {what} within {WITHIN:?}: {status}"
            );
            if shown {
                return status;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Polls `status` until its waiting view of `team` has an item about `subject` (`mail` or
    /// `worker`, with its id) with `reason`, and gives it with the whole team; fails past
    /// [`WITHIN`] from `since`.
    fn wait_item(
        &self,
        c: &mut Connection,
        team: &str,
        (subject, id): (&str, u64),
        reason: &str,
        since: Instant,
    ) -> (Value, Value) {
        let what = format!("a {reason} item for {subject} {id}");
        let status = self.wait_status(c, team, since, &what, |status| {
            item_of(status, subject, id)
                .iter()
                .any(|item| item["reason"] == reason)
        });
        let item = item_of(&status, subject, id)
            .into_iter()
            .find(|item| item["reason"] == reason)
            .cloned()
            .unwrap();
        (item, status)
    }
}

fn refusal(answer: &Value) -> &str {
    answer["error"]["data"]["refusal"]
        .as_str()
        .unwrap_or_else(|| panic!("{answer}"))
}

fn item_of<'a>(status: &'a Value, subject: &str, id: u64) -> Vec<&'a Value> {
    status["waiting"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item[subject] == id)
        .collect()
}

fn mail_of(status: &Value, id: u64) -> Value {
    status["mail"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["mail"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no mail {id}: {status}"))
}

/// One team `crew` with one worker playing `plan`, and a mail sent to it; the Human's
/// participant id is 1.
fn one_worker(
    world: &World,
    plan: &str,
    env: &[(&str, &str)],
) -> (Daemon, Connection, Human, u64, u64) {
    plan_roles(&world.state, &[("peer", plan)]);
    let daemon = Daemon::start_with(&world.state, env);
    let mut c = daemon.connect();
    let human = Human::of(&daemon);
    human.found(&mut c, "crew", &world.project);
    let peer = human.start(&mut c, "crew", "peer");
    eventually("the worker to start", || {
        started(&world.state, peer).is_some()
    });
    let mail = human.send(&mut c, "crew", peer, "1", &"x".repeat(200_000));
    (daemon, c, human, peer, mail)
}

const HUMAN: u64 = 1;

/// Fault 1: a worker's process crashes mid-turn. Its batch returns, marked redelivered, and
/// the worker and its mail wait on the Human, who may start it again.
#[test]
fn a_worker_that_crashed_mid_turn_waits_on_the_human() {
    let world = World::new();
    let (_daemon, mut c, human, peer, mail) = one_worker(&world, "process-ended", &[]);
    let since = Instant::now();
    let (worker, status) = human.wait_item(&mut c, "crew", ("worker", peer), "stopped", since);
    assert_eq!(worker["party"], HUMAN, "{worker}");
    assert!(
        worker["detail"]
            .as_str()
            .unwrap()
            .contains("its process ended"),
        "{worker}"
    );
    let waiting = item_of(&status, "mail", mail);
    assert_eq!(waiting.len(), 1, "{status}");
    assert_eq!(waiting[0]["reason"], "recipient_stopped");
    assert_eq!(waiting[0]["party"], HUMAN);
    let row = mail_of(&status, mail);
    assert_eq!(row["state"], "recorded");
    assert_eq!(row["redelivered"], true);
    assert_eq!(row["from"], HUMAN);
    assert_eq!(row["to"], peer);
    let worker = status["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["participant"] == peer)
        .unwrap();
    assert_eq!(worker["state"], "stopped", "{status}");
    assert_eq!(worker["isolation"], "none", "{status}");
    assert_eq!(worker["agent"], "claude-code", "{status}");
}

/// Fault 2: a coding agent never reports the end of its turn. After 45 of the view's seconds
/// without an event, the worker is shown silent and waits on its starter, the Human; time
/// changes nothing else: its mail stays offered.
#[test]
fn a_turn_with_no_end_is_shown_silent_and_waits_on_the_starter() {
    let world = World::new();
    // One of the view's seconds is 20 ms: silent after 0.9 s.
    let (_daemon, mut c, human, peer, mail) =
        one_worker(&world, "silent", &[("DESCANT_TEST_SECOND_MS", "20")]);
    let since = Instant::now();
    let (worker, status) = human.wait_item(&mut c, "crew", ("worker", peer), "silent", since);
    assert_eq!(worker["party"], HUMAN, "{worker}");
    let waiting = item_of(&status, "mail", mail);
    assert_eq!(waiting[0]["reason"], "in_turn", "{status}");
    assert_eq!(waiting[0]["party"], peer, "{status}");
    assert_eq!(mail_of(&status, mail)["state"], "offered");
    assert!(matches!(world.mail_state(mail), MailState::Offered(_)));
}

/// Fault 3: a turn is interrupted. Its batch is offered again in the next turn, marked
/// redelivered, and waits on the worker while that turn runs; once it completes, nothing waits.
#[test]
fn an_interrupted_turns_mail_waits_on_the_worker_in_its_next_turn() {
    let world = World::new();
    let (_daemon, mut c, human, peer, mail) =
        one_worker(&world, "interrupted-before-output,completed~held", &[]);
    // Offered again in the second turn, held open: the first ended unfinished.
    let status = human.wait_status(&mut c, "crew", Instant::now(), "offered again", |s| {
        let row = mail_of(s, mail);
        row["state"] == "offered" && row["redelivered"] == true
    });
    let item = item_of(&status, "mail", mail)[0];
    assert_eq!(item["reason"], "in_turn", "{status}");
    assert_eq!(item["party"], peer, "{status}");
    let worker = item_of(&status, "worker", peer)[0];
    assert_eq!(worker["reason"], "working", "{status}");
    assert_eq!(worker["party"], peer, "{status}");

    release(&world.state, peer, 1);
    eventually("the mail to be acknowledged", || {
        matches!(world.mail_state(mail), MailState::Acknowledged(_))
    });
    let status = human.status(&mut c, "crew");
    assert_eq!(status["waiting"], json!([]), "{status}");
    assert_eq!(status["mail"], json!([]), "{status}");
}

/// Fault 4: a worker stops reading its input. It is stopped once the batch has waited 5
/// seconds to be written, and the view says it was not reading.
#[test]
fn a_worker_that_stops_reading_is_shown_stopped_for_not_reading() {
    let world = World::new();
    let (_daemon, mut c, human, peer, mail) = one_worker(&world, "mute", &[]);
    let since = Instant::now();
    let (worker, status) = human.wait_item(&mut c, "crew", ("worker", peer), "stopped", since);
    assert!(
        worker["detail"]
            .as_str()
            .unwrap()
            .contains("it is not reading its input"),
        "{worker}"
    );
    assert_eq!(worker["party"], HUMAN);
    assert_eq!(
        item_of(&status, "mail", mail)[0]["reason"],
        "recipient_stopped"
    );
    assert_eq!(mail_of(&status, mail)["redelivered"], true);
}

/// Fault 5: the daemon is killed without warning and restarted. Its worker was swept, its
/// open turn ended unfinished, and the view shows why.
#[test]
fn after_a_killed_daemon_restarts_the_view_shows_why_its_workers_stopped() {
    let world = World::new();
    let (daemon, c, _human, peer, mail) = one_worker(&world, "completed~held", &[]);
    eventually("the mail to be offered", || {
        matches!(world.mail_state(mail), MailState::Offered(_))
    });
    drop(c);
    daemon.kill();
    let since = Instant::now();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::of(&daemon);
    let (worker, status) = human.wait_item(&mut c, "crew", ("worker", peer), "stopped", since);
    assert!(
        worker["detail"]
            .as_str()
            .unwrap()
            .contains("the daemon started again after it was killed"),
        "{worker}"
    );
    assert_eq!(worker["party"], HUMAN);
    let row = mail_of(&status, mail);
    assert_eq!(
        (row["state"].clone(), row["redelivered"].clone()),
        (json!("recorded"), json!(true))
    );
}

/// Fault 6 does not arise in Phase 1: a prompt is refused at once, the refusal is in `status`,
/// and the turn completes, so nothing waits.
#[test]
fn a_refused_prompt_is_a_refusal_and_nothing_waits() {
    let world = World::new();
    let (_daemon, mut c, human, _peer, mail) = one_worker(&world, "permission-refused", &[]);
    eventually("the mail to be acknowledged", || {
        matches!(world.mail_state(mail), MailState::Acknowledged(_))
    });
    let status = human.status(&mut c, "crew");
    assert_eq!(status["waiting"], json!([]), "{status}");
    let refusals = status["refusals"].as_array().unwrap();
    assert!(
        refusals
            .iter()
            .any(|r| r["detail"].as_str().unwrap().contains("Bash")),
        "{status}"
    );
}

/// The Human's mail waits on the Human, and a worker's mail to it is read with `inbox`.
#[test]
fn mail_to_the_human_waits_on_the_human() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::of(&daemon);
    human.found(&mut c, "crew", &world.project);
    // A worker known to the store with a credential of its own: written while the daemon runs.
    let mut store = world.store();
    let team = store.teams().unwrap()[0].id;
    let worker = store
        .add_worker(
            team,
            "peer",
            "claude-code",
            None,
            ParticipantId::new(HUMAN),
            "none",
        )
        .unwrap();
    store
        .set_credential_hash(worker, &common::hash("w"))
        .unwrap();
    drop(store);
    let sent = c.call(
        "send",
        &json!({"credential": "w", "to": "lead", "client_id": "1", "body": "for you"}),
    );
    let mail = sent["result"]["mail"].as_u64().unwrap();
    let (item, _) = human.wait_item(&mut c, "crew", ("mail", mail), "unread", Instant::now());
    assert_eq!(item["party"], HUMAN);
    assert!(item["detail"].as_str().unwrap().contains("descant inbox"));
}

/// `team.close`: the team's workers stop; from then on it takes no call, neither the Human's
/// naming it nor its workers'; a call naming no team chooses among the open ones; its record
/// and mail are kept; `health` and `inbox` leave it out; a worker may not close a team.
#[test]
fn a_closed_team_takes_no_call_and_keeps_its_record_and_mail() {
    let world = World::new();
    let (daemon, mut c, human, peer, mail) = one_worker(&world, "completed~held", &[]);
    human.found(&mut c, "other", &world.project);
    eventually("the mail to be offered", || {
        matches!(world.mail_state(mail), MailState::Offered(_))
    });
    let (pid, _, _) = started(&world.state, peer).unwrap();
    let credential =
        std::fs::read_to_string(world.state.workers().join(format!("{peer}.credential")))
            .unwrap()
            .trim()
            .to_owned();

    // A worker may not close a team, not even its own.
    let answer = c.call(
        "team.close",
        &json!({"credential": credential, "team": "crew"}),
    );
    assert_eq!(refusal(&answer), "not_registered", "{answer}");

    let closed = human.call(&mut c, "team.close", json!({"team": "crew"}));
    assert_eq!(
        closed["result"],
        json!({"workers": 1, "unacknowledged": 1}),
        "{closed}"
    );
    assert!(!alive(pid), "its worker stopped");

    // Every call naming it is refused, with what happened in words.
    for (method, args) in [
        (
            "send",
            json!({"team": "crew", "to": "peer", "client_id": "2", "body": "hi"}),
        ),
        ("start", json!({"team": "crew", "role": "peer"})),
        ("start", json!({"team": "crew", "participant": peer})),
        ("stop", json!({"team": "crew", "participant": peer})),
        ("team.describe", json!({"team": "crew"})),
        ("team.close", json!({"team": "crew"})),
    ] {
        let answer = human.call(&mut c, method, args);
        assert_eq!(refusal(&answer), "not_a_member", "{method}: {answer}");
        assert!(
            answer["error"]["message"]
                .as_str()
                .unwrap()
                .contains("closed"),
            "{method}: {answer}"
        );
    }
    // Its worker's credential is gone with its stop.
    let answer = c.call(
        "send",
        &json!({"credential": credential, "to": "lead", "client_id": "3", "body": "hi"}),
    );
    assert_eq!(refusal(&answer), "not_registered", "{answer}");
    // A call naming no team acts in the one open team.
    let described = human.call(&mut c, "team.describe", json!({}));
    assert_eq!(described["result"]["team"], "other", "{described}");
    let unknown = human.call(&mut c, "team.close", json!({"team": "ghost"}));
    assert_eq!(refusal(&unknown), "not_a_member", "{unknown}");

    // `status` lists it as closed alone; `health` leaves it out and passes.
    let status = human.status(&mut c, "crew");
    assert_eq!(status["closed"], true, "{status}");
    assert_eq!(status["participants"], json!([]), "{status}");
    let health = human.call(&mut c, "health", json!({}));
    let teams = health["result"]["teams"].as_array().unwrap();
    assert_eq!(teams.len(), 1, "{health}");
    assert_eq!(teams[0]["name"], "other", "{health}");

    // Its record and mail are kept.
    drop(c);
    drop(daemon);
    let store = world.store();
    let team = store.teams().unwrap()[0].clone();
    assert!(team.closed);
    assert!(store.mail(MailId::new(mail)).unwrap().is_some());
    let records = store.records(team.id).unwrap();
    assert!(
        records.iter().any(|r| r.kind == RecordKind::Close),
        "{records:?}"
    );
    assert!(
        records.iter().any(|r| r.kind == RecordKind::Start),
        "{records:?}"
    );
}

/// A team whose kept score no longer checks fails `health` until it is closed; closing it is
/// the fix `health` gives.
#[test]
fn closing_a_team_whose_score_no_longer_checks_lets_health_pass() {
    let world = World::new();
    drop(Daemon::start(&world.state));
    let mut store = world.store();
    store
        .found_team(
            "old",
            "mine",
            "descant_score = 1\nfounder = \"lead\"\n",
            "lead",
            "/",
        )
        .unwrap();
    drop(store);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::of(&daemon);
    let health = human.call(&mut c, "health", json!({}));
    let fix = health["result"]["teams"][0]["problem"]["fix"]
        .as_str()
        .unwrap();
    assert!(fix.contains("descant team close old"), "{health}");

    let closed = human.call(&mut c, "team.close", json!({"team": "old"}));
    assert_eq!(closed["result"]["workers"], 0, "{closed}");
    let health = human.call(&mut c, "health", json!({}));
    assert_eq!(health["result"]["teams"], json!([]), "{health}");
}

/// AC-021: with 100,000 recorded mails, and refusals as many, `status` answers within 500 ms
/// and a restarted daemon within 10 seconds, with the open items of AC-012 among them. The
/// history is of both kinds: mail to a worker, acknowledged, and mail to the Human, which no
/// turn acknowledges in Phase 1 and so stays unread; of that, `status` gives the latest 20.
#[test]
fn status_and_a_restart_stay_fast_with_100000_mails() {
    let world = World::new();
    let (daemon, mut c, human, peer, mail) = one_worker(&world, "mute", &[]);
    human.wait_item(&mut c, "crew", ("worker", peer), "stopped", Instant::now());
    drop(c);
    drop(daemon);
    let mut store = world.store();
    let team = store.teams().unwrap()[0].id;
    store
        .record_history(
            team,
            ParticipantId::new(HUMAN),
            ParticipantId::new(peer),
            100_000,
        )
        .unwrap();
    store
        .record_unread(
            team,
            ParticipantId::new(peer),
            ParticipantId::new(HUMAN),
            100_000,
        )
        .unwrap();
    drop(store);

    let since = Instant::now();
    let daemon = Daemon::start(&world.state);
    let restarted = since.elapsed();
    assert!(
        since.elapsed() < Duration::from_secs(10),
        "{:?}",
        since.elapsed()
    );
    let mut c = daemon.connect();
    let human = Human::of(&daemon);
    let mut took = Vec::new();
    for _ in 0..10 {
        let asked = Instant::now();
        let status = human.status(&mut c, "crew");
        took.push(asked.elapsed());
        assert_eq!(status["mail"].as_array().unwrap().len(), 1 + 20);
        assert_eq!(status["older_human_mail"], true);
        assert!(
            status.to_string().len() < 64 * 1024,
            "the answer stays small"
        );
        assert_eq!(status["refusals"].as_array().unwrap().len(), 20);
        assert_eq!(item_of(&status, "mail", mail).len(), 1);
    }
    let slowest = took.iter().max().unwrap();
    eprintln!("AC-021: restart answered in {restarted:?}; status took {took:?}");
    assert!(*slowest < Duration::from_millis(500), "{took:?}");
}

/// The ids, states and redelivered marks of a page of `view`.
fn page_of(page: &Value) -> Vec<(u64, String, bool)> {
    page["mails"]
        .as_array()
        .unwrap_or_else(|| panic!("{page}"))
        .iter()
        .map(|m| {
            (
                m["mail"].as_u64().unwrap(),
                m["state"].as_str().unwrap().to_owned(),
                m["redelivered"].as_bool().unwrap(),
            )
        })
        .collect()
}

/// AC-015: `view` gives what `status` gives, and each open team's latest 50 mails, newest
/// first, recorded, offered and acknowledged alike, with sender, recipient and the redelivered
/// mark; the page before the oldest shown goes back to the team's first mail, and the last page
/// says nothing is older. Another team's mail is in neither.
#[test]
fn view_gives_each_teams_latest_50_mails_in_every_state_and_pages_back() {
    let world = World::new();
    // The first mail is offered again in a second turn, held open: offered, and redelivered.
    let (_daemon, mut c, human, peer, first) =
        one_worker(&world, "interrupted-before-output,completed~held", &[]);
    human.found(&mut c, "other", &world.project);
    human.wait_status(&mut c, "crew", Instant::now(), "offered again", |s| {
        let row = mail_of(s, first);
        row["state"] == "offered" && row["redelivered"] == true
    });
    // History: 60 acknowledged mails, another team's mail, then 30 unread ones to the Human.
    let mut store = world.store();
    let teams = store.teams().unwrap();
    let (crew, other) = (teams[0].id, teams[1].id);
    let other_human = store.human_memberships().unwrap()[1].participant;
    let (human_id, peer_id) = (ParticipantId::new(HUMAN), ParticipantId::new(peer));
    store.record_history(crew, human_id, peer_id, 60).unwrap();
    store
        .record_unread(other, other_human, other_human, 5)
        .unwrap();
    store.record_unread(crew, peer_id, human_id, 30).unwrap();
    drop(store);
    let last = human.send(&mut c, "crew", peer, "2", "later");

    let mut crews_mail: Vec<u64> = (first..=first + 60).collect();
    crews_mail.extend(first + 66..=first + 95);
    crews_mail.push(last);
    assert_eq!(last, first + 96, "mail ids follow one another");
    crews_mail.reverse();

    let answer = human.call(&mut c, "view", json!({}));
    let result = &answer["result"];
    let names: Vec<&str> = result["teams"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["crew", "other"], "{answer}");
    // What `status` gives of the team.
    let status = human.status(&mut c, "crew");
    assert_eq!(result["teams"][0]["participants"], status["participants"]);
    assert_eq!(result["teams"][0]["mail"], status["mail"]);
    assert_eq!(result["teams"][0]["refusals"], status["refusals"]);

    let pages = result["mail"].as_array().unwrap();
    assert_eq!(pages.len(), 2, "{answer}");
    assert_eq!(pages[0]["team"], "crew");
    assert_eq!(pages[0]["older"], true);
    let latest = page_of(&pages[0]);
    let ids: Vec<u64> = latest.iter().map(|m| m.0).collect();
    assert_eq!(ids, crews_mail[..50]);
    assert_eq!(latest[0], (last, "recorded".to_owned(), false));
    let newest = &pages[0]["mails"][0];
    assert_eq!(
        (&newest["from"], &newest["to"]),
        (&json!(HUMAN), &json!(peer))
    );
    let to_human = &pages[0]["mails"][1];
    assert_eq!(
        (&to_human["from"], &to_human["to"]),
        (&json!(peer), &json!(HUMAN))
    );
    assert_eq!(latest[1].1, "recorded");
    assert_eq!(latest[49].1, "acknowledged");
    assert_eq!(pages[1]["team"], "other");
    assert_eq!(pages[1]["older"], false);
    assert_eq!(page_of(&pages[1]).len(), 5);

    // The page before the oldest shown: the rest, down to the first mail.
    let before = ids[49];
    let answer = human.call(&mut c, "view", json!({"team": "crew", "before": before}));
    let result = &answer["result"];
    assert_eq!(result["teams"], json!([]), "{answer}");
    let pages = result["mail"].as_array().unwrap();
    assert_eq!(pages.len(), 1, "{answer}");
    assert_eq!(pages[0]["team"], "crew");
    assert_eq!(
        pages[0]["older"], false,
        "nothing is older than the first mail"
    );
    let older = page_of(&pages[0]);
    let ids: Vec<u64> = older.iter().map(|m| m.0).collect();
    assert_eq!(ids, crews_mail[50..]);
    assert!(
        older[..older.len() - 1]
            .iter()
            .all(|m| m.1 == "acknowledged")
    );
    assert_eq!(older.last(), Some(&(first, "offered".to_owned(), true)));
}

/// `view` is the Human's: a worker's credential is `not_registered` for it. A closed team is
/// listed by its name alone, with no page of mail, and a page of it, or of a team that does not
/// exist, is `not_a_member`; a team without a mail, or a mail without a team, is a fault of the
/// call.
#[test]
fn view_is_the_humans_and_leaves_closed_teams_out() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let human = Human::of(&daemon);
    human.found(&mut c, "crew", &world.project);
    human.found(&mut c, "other", &world.project);
    let mut store = world.store();
    let team = store.teams().unwrap()[0].id;
    let worker = store
        .add_worker(
            team,
            "peer",
            "claude-code",
            None,
            ParticipantId::new(HUMAN),
            "none",
        )
        .unwrap();
    store
        .set_credential_hash(worker, &common::hash("w"))
        .unwrap();
    drop(store);
    let sent = c.call(
        "send",
        &json!({"credential": "w", "to": "lead", "client_id": "1", "body": "for you"}),
    );
    let mail = sent["result"]["mail"].as_u64().unwrap();

    for args in [json!({}), json!({"team": "crew", "before": mail + 1})] {
        let mut args = args;
        args["credential"] = json!("w");
        let answer = c.call("view", &args);
        assert_eq!(refusal(&answer), "not_registered", "{answer}");
    }

    let closed = human.call(&mut c, "team.close", json!({"team": "other"}));
    assert_eq!(closed["result"]["workers"], 0, "{closed}");
    let answer = human.call(&mut c, "view", json!({}));
    let teams = answer["result"]["teams"].as_array().unwrap();
    assert_eq!(teams.len(), 2, "{answer}");
    assert_eq!(teams[1]["closed"], true, "{answer}");
    assert_eq!(teams[1]["participants"], json!([]), "{answer}");
    let pages = answer["result"]["mail"].as_array().unwrap();
    assert_eq!(pages.len(), 1, "{answer}");
    assert_eq!(pages[0]["team"], "crew");
    assert_eq!(
        page_of(&pages[0]),
        [(mail, "recorded".to_owned(), false)],
        "{answer}"
    );

    let answer = human.call(&mut c, "view", json!({"team": "other", "before": 100}));
    assert_eq!(refusal(&answer), "not_a_member", "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("closed"),
        "{answer}"
    );
    let answer = human.call(&mut c, "view", json!({"team": "ghost", "before": 100}));
    assert_eq!(refusal(&answer), "not_a_member", "{answer}");
    for args in [json!({"team": "crew"}), json!({"before": 100})] {
        let answer = human.call(&mut c, "view", args);
        assert_eq!(answer["error"]["code"], -32602, "{answer}");
    }
}
