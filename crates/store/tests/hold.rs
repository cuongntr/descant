//! A worker held after failed turns of its provider (FEAT-004 design, "Failed turns reported
//! upward"): the count of failures, the hold with its alerts in one transaction, the retry, and
//! a crash at each of their writes (AC-023).

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use descant_domain::ids::{ClientId, ParticipantId, TurnId};
use descant_domain::mail::{Body, Label, MailState};
use descant_domain::turn::{Failure, OpenTurn, Outcome, ReportedEnd, Settlement, UnfinishedTurn};
use descant_store::{Alert, Hold, NewMail, RecordKind, Sent, Store};

use common::Fixture;

/// Opens a turn of the fixture's worker with its pending mail, and ends it as `end` says.
fn turn(f: &mut Fixture, end: &ReportedEnd) -> (TurnId, Settlement) {
    let pending = f.store.pending_for(f.worker).unwrap();
    let id = f.store.next_turn_id().unwrap();
    let (open, offer) = OpenTurn::open(id, f.worker, None, &pending).unwrap();
    f.store.apply(&offer).unwrap();
    (id, open.settle(end))
}

fn ended(outcome: Outcome, failure: Option<Failure>) -> ReportedEnd {
    ReportedEnd {
        agent_turn: None,
        outcome,
        failure,
    }
}

fn provider() -> ReportedEnd {
    ended(Outcome::Failed, Some(Failure::provider("529 Overloaded")))
}

/// Ends a turn unfinished with its batch returned, as the daemon does for one that does not
/// hold the worker.
fn unfinished(f: &mut Fixture, end: &ReportedEnd) -> TurnId {
    let (id, settled) = turn(f, end);
    let Settlement::Unfinished(turn) = settled else {
        panic!("unfinished")
    };
    let offered = f.store.offered_in(id).unwrap();
    f.store
        .apply(&turn.return_batch(&offered).unwrap())
        .unwrap();
    id
}

fn completed(f: &mut Fixture) {
    let (id, settled) = turn(f, &ended(Outcome::Completed, None));
    let Settlement::Completed(proof) = settled else {
        panic!("completes")
    };
    let offered = f.store.offered_in(id).unwrap();
    f.store
        .apply(&proof.acknowledge(&offered).unwrap())
        .unwrap();
}

fn alert(f: &Fixture, turn: TurnId) -> Alert {
    Alert {
        team: f.team,
        worker: f.worker,
        recipient: f.human,
        client_id: format!("held:{}:{}:{}", f.worker.get(), turn.get(), f.human.get()),
        body: "This alert is Descant's".into(),
    }
}

/// Ends a turn the provider failed and holds the worker with its alert, as the daemon does at
/// the failure that holds it.
fn held(f: &mut Fixture) -> TurnId {
    let (id, settled) = turn(f, &provider());
    let Settlement::Unfinished(turn) = settled else {
        panic!("unfinished")
    };
    hold(f, id, turn);
    id
}

fn hold(f: &mut Fixture, id: TurnId, turn: UnfinishedTurn) {
    let offered = f.store.offered_in(id).unwrap();
    let batch = turn.return_batch(&offered).unwrap();
    let hold = Hold {
        team: f.team,
        worker: f.worker,
        turn: id,
        detail: "held".into(),
    };
    let alert = alert(f, id);
    f.store.apply_holding(&batch, &hold, &[alert]).unwrap();
}

/// The client id and text of each alert in the fixture's file.
fn alerts(f: &Fixture) -> Vec<(String, String)> {
    let conn = rusqlite::Connection::open(&f.path).unwrap();
    let mut select = conn
        .prepare("SELECT client_id, body FROM mail WHERE kind = 'alert' ORDER BY id")
        .unwrap();
    select
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn only_failures_of_the_provider_since_the_last_completed_turn_count() {
    let mut f = common::fixture();
    f.send_to_worker(1);
    assert_eq!(f.store.provider_failures(f.worker).unwrap(), 0);
    unfinished(&mut f, &provider());
    // An interruption and a failure of another class neither count nor break the row.
    unfinished(&mut f, &ended(Outcome::Interrupted, None));
    let other = Failure::other("usage limit");
    unfinished(&mut f, &ended(Outcome::Failed, Some(other)));
    unfinished(&mut f, &provider());
    assert_eq!(f.store.provider_failures(f.worker).unwrap(), 2);
    completed(&mut f);
    assert_eq!(f.store.provider_failures(f.worker).unwrap(), 0);
}

#[test]
fn a_hold_is_written_with_its_alert_and_a_retry_ends_it_and_counts() {
    let mut f = common::fixture();
    let [mail] = f.send_to_worker(1)[..] else {
        unreachable!()
    };
    unfinished(&mut f, &provider());
    let turn = held(&mut f);
    let state = f.store.hold_of(f.worker).unwrap();
    assert_eq!((state.held, state.retries), (Some(turn), 0));
    // Its batch is pending again, marked, and offered to no one.
    let row = f.store.mail(mail).unwrap().unwrap().row();
    assert_eq!(row.state, MailState::Recorded);
    assert!(row.redelivered);
    let records = f.store.records(f.team).unwrap();
    assert_eq!(
        records
            .iter()
            .filter(|r| r.kind == RecordKind::Held)
            .count(),
        1
    );
    assert_eq!(alerts(&f).len(), 1);
    // The same alert again writes nothing.
    f.store.send_alerts(&[alert(&f, turn)]).unwrap();
    assert_eq!(alerts(&f).len(), 1);

    assert!(f.store.retry(f.team, f.worker, f.human, "retried").unwrap());
    let state = f.store.hold_of(f.worker).unwrap();
    assert_eq!((state.held, state.retries), (None, 1));
    // A worker that is not held is not retried, and nothing is counted.
    assert!(!f.store.retry(f.team, f.worker, f.human, "again").unwrap());
    assert_eq!(f.store.hold_of(f.worker).unwrap().retries, 1);
    let records = f.store.records(f.team).unwrap();
    assert_eq!(
        records
            .iter()
            .filter(|r| r.kind == RecordKind::Retry)
            .count(),
        1
    );
    // A completed turn ends the count of retries.
    completed(&mut f);
    let row = f.store.mail(mail).unwrap().unwrap().row();
    assert!(matches!(row.state, MailState::Acknowledged(_)));
    assert_eq!(f.store.hold_of(f.worker).unwrap().retries, 0);
}

/// A worker cannot keep its alert from being written by sending a mail of its own with the
/// alert's client id first.
#[test]
fn a_client_id_the_worker_used_first_does_not_keep_its_alert_out() {
    let mut f = common::fixture();
    f.send_to_worker(1);
    let turn = TurnId::new(1);
    let forged = NewMail {
        team: f.team,
        sender: f.worker,
        recipient: f.human,
        client_id: ClientId::new(alert(&f, turn).client_id),
        body: Body::new("nothing to see"),
        label: Label::default(),
    };
    assert!(matches!(f.store.send(&forged).unwrap(), Sent::Recorded(_)));
    assert_eq!(held(&mut f), turn);
    let written = alerts(&f);
    assert_eq!(written.len(), 1, "{written:?}");
    assert!(written[0].0.starts_with("held:2:1:1~"), "{written:?}");
    // Written once all the same.
    f.store.send_alerts(&[alert(&f, turn)]).unwrap();
    assert_eq!(alerts(&f).len(), 1);
}

// --- A crash at each write of a hold with its alert, and of a retry. ---

const POINT: &str = "DESCANT_TEST_CRASH_POINT";
const DB: &str = "DESCANT_TEST_HOLD_DB";
const STEP: &str = "DESCANT_TEST_HOLD_STEP";

/// Run only as the child of a crash test: `setup` writes a worker with one mail and one failed
/// turn of its provider; `hold` holds it at a second; `retry` retries a held worker. As an
/// ordinary test it does nothing.
#[test]
fn hold_crash_helper() {
    let (Ok(step), Ok(db)) = (std::env::var(STEP), std::env::var(DB)) else {
        return;
    };
    let mut f = reopen(Path::new(&db));
    match step.as_str() {
        "setup" => {
            f.send_to_worker(1);
            unfinished(&mut f, &provider());
        }
        "hold" => {
            held(&mut f);
        }
        "retry" => {
            f.store.retry(f.team, f.worker, f.human, "retried").unwrap();
        }
        other => panic!("unknown step {other}"),
    }
}

/// The fixture's team in the file at `path`, made when it is new.
fn reopen(path: &Path) -> Fixture {
    if path.exists() {
        let store = Store::open(path).unwrap();
        Fixture {
            dir: tempfile::tempdir().unwrap(),
            path: path.to_owned(),
            store,
            team: descant_domain::ids::TeamId::new(1),
            human: ParticipantId::new(1),
            worker: ParticipantId::new(2),
        }
    } else {
        common::fixture_at(path)
    }
}

/// Runs the helper's `steps` in a new file, the last with the crash point armed, and reopens it.
fn crashed_at(steps: &[&str], point: &str) -> (tempfile::TempDir, Fixture) {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("descant.db");
    let run = |step: &str, point: Option<&str>| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["hold_crash_helper", "--exact", "--test-threads=1"])
            .env(DB, &path)
            .env(STEP, step)
            .env_remove(POINT)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(point) = point {
            command.env(POINT, point);
        }
        command.status().unwrap()
    };
    let (last, before) = steps.split_last().unwrap();
    for step in before {
        assert!(run(step, None).success(), "{step} failed");
    }
    let status = run(last, Some(point));
    assert_eq!(status.success(), point == "none", "{last} at {point}");
    let f = reopen(&path);
    (dir, f)
}

/// Whether the worker is held, its turns, its mail's state, its Held records and its alerts.
fn hold_state(f: &Fixture) -> (bool, usize, MailState, usize, usize) {
    let held = f.store.hold_of(f.worker).unwrap().held.is_some();
    let open = f.store.open_turns().unwrap().len();
    let mail = f
        .store
        .mail(descant_domain::ids::MailId::new(1))
        .unwrap()
        .unwrap()
        .row()
        .state;
    let records = f.store.records(f.team).unwrap();
    let held_records = records
        .iter()
        .filter(|r| r.kind == RecordKind::Held)
        .count();
    (held, open, mail, held_records, alerts(f).len())
}

#[test]
fn ac_023_a_crash_at_each_write_of_a_hold_leaves_all_of_it_or_none() {
    for point in ["hold", "alert"] {
        let (_dir, f) = crashed_at(&["setup", "hold"], point);
        let (held, open, mail, records, alerts) = hold_state(&f);
        // None of it: the turn is still open, its mail offered, as a killed daemon leaves it.
        assert_eq!(
            (held, open, records, alerts),
            (false, 1, 0, 0),
            "at {point}"
        );
        assert!(
            matches!(mail, MailState::Offered(_)),
            "at {point}: {mail:?}"
        );
    }
    let (_dir, f) = crashed_at(&["setup", "hold"], "none");
    assert_eq!(
        hold_state(&f),
        (true, 0, MailState::Recorded, 1, 1),
        "all of it"
    );
}

#[test]
fn ac_023_a_crash_in_a_retry_leaves_the_worker_held_and_uncounted() {
    let (_dir, f) = crashed_at(&["setup", "hold", "retry"], "retry");
    let state = f.store.hold_of(f.worker).unwrap();
    assert!(state.held.is_some());
    assert_eq!(state.retries, 0);
    let records = f.store.records(f.team).unwrap();
    assert!(records.iter().all(|r| r.kind != RecordKind::Retry));

    let (_dir, f) = crashed_at(&["setup", "hold", "retry"], "none");
    let state = f.store.hold_of(f.worker).unwrap();
    assert_eq!((state.held, state.retries), (None, 1));
}
