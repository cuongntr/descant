//! The daemon killed between the steps of a delivery (FEAT-002 design, "Mail lifecycle"): after
//! the offer commit, after a failed write to the worker, and after the bind. Each time the
//! process is killed with SIGKILL, and the state it leaves must be one from which the recovery
//! rule ends the turn unfinished and returns its batch marked redelivered, after which the
//! next turn delivers it.
//!
//! The killed process is this test binary run again with `crash_helper` selected and the step
//! in an environment variable.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use descant_domain::batch::TurnRow;
use descant_domain::ids::{AgentTurnId, ClientId, ParticipantId, ParticipantKind, TurnId};
use descant_domain::mail::{Body, MailState};
use descant_domain::turn::{
    AbandonCause, OpenTurn, Outcome, ReportedEnd, Settlement, UnfinishedReason,
};
use descant_store::{NewMail, Store};

const STEP: &str = "DESCANT_TEST_CRASH_STEP";
const DB: &str = "DESCANT_TEST_CRASH_DB";
const WORKER: ParticipantId = ParticipantId::new(2);
/// Printed by the helper when its step is committed. The test harness may print on the same
/// line, so it is matched as a substring.
const READY: &str = "<descant-crash-helper-ready>";

/// Run only as the child of a crash test: does the step's work, says `ready`, and waits to be
/// killed. As an ordinary test it does nothing.
#[test]
fn crash_helper() {
    let (Ok(step), Ok(db)) = (std::env::var(STEP), std::env::var(DB)) else {
        return;
    };
    let mut store = Store::open(Path::new(&db)).unwrap();
    let pending = store.pending_for(WORKER).unwrap();
    let id = store.next_turn_id().unwrap();
    let (mut turn, offer) = OpenTurn::open(id, WORKER, None, &pending).unwrap();
    store.apply(&offer).unwrap();
    match step.as_str() {
        "offer" => {}
        "write_failed" => {
            // A worker whose input is already closed: the write fails, and the daemon dies
            // before it ends the turn.
            let mut worker = Command::new("true").stdin(Stdio::piped()).spawn().unwrap();
            let mut input = worker.stdin.take().unwrap();
            worker.wait().unwrap();
            assert!(
                input.write_all(&vec![b'x'; 1 << 16]).is_err(),
                "the write was expected to fail"
            );
        }
        "bind" => store
            .apply(&turn.bind(AgentTurnId::new("turn-abc")).unwrap())
            .unwrap(),
        other => panic!("unknown step {other}"),
    }
    println!("{READY}");
    std::io::stdout().flush().unwrap();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

/// A team with the Human, one worker, and two mails to it, in a new file.
fn setup() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("descant.db");
    let mut store = Store::open(&path).unwrap();
    let team = store.create_team("t", "lead-peer").unwrap();
    let human = store
        .add_participant(team, "human", ParticipantKind::Human)
        .unwrap();
    let worker = store
        .add_participant(team, "lead", ParticipantKind::Worker)
        .unwrap();
    assert_eq!(worker, WORKER);
    for n in 1..=2 {
        let mail = NewMail {
            team,
            sender: human,
            recipient: WORKER,
            client_id: ClientId::new(format!("c-{n}")),
            body: Body::new(format!("mail {n}")),
        };
        store.send(&mail).unwrap();
    }
    (dir, path)
}

/// Runs the helper to `step`, kills it with SIGKILL once it is ready, and reopens the file.
fn killed_after(step: &str) -> (tempfile::TempDir, Store) {
    let (dir, path) = setup();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["crash_helper", "--exact", "--nocapture", "--test-threads=1"])
        .env(STEP, step)
        .env(DB, &path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let ready = stdout
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains(READY));
    child.kill().unwrap();
    let status = child.wait().unwrap();
    assert!(ready, "the helper stopped before step {step}: {status}");
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(9), "not killed by SIGKILL");
    }
    (dir, Store::open(&path).unwrap())
}

/// What every kill must leave: one open turn holding both mails, which recovery ends
/// unfinished, after which the next turn delivers both, still marked.
fn recovers(mut store: Store, bound: Option<&str>) {
    let open = store.open_turns().unwrap();
    let [turn] = open.as_slice() else {
        panic!("expected one open turn, found {open:?}")
    };
    let turn = turn.id();
    assert_eq!(turn, TurnId::new(1));
    assert_eq!(
        turn_of(&store, turn),
        TurnRow::Open(bound.map(AgentTurnId::new))
    );
    assert_eq!(store.offered_in(turn).unwrap().len(), 2);

    assert_eq!(
        store
            .abandon_open_turns(AbandonCause::DaemonRestarted)
            .unwrap(),
        [turn]
    );
    let cause = UnfinishedReason::Abandoned(AbandonCause::DaemonRestarted);
    assert_eq!(turn_of(&store, turn), TurnRow::Unfinished(cause));
    let pending = store.pending_for(WORKER).unwrap();
    assert_eq!(pending.len(), 2);
    assert!(
        pending
            .iter()
            .all(|m| m.row().redelivered && m.row().state == MailState::Recorded)
    );

    let next = store.next_turn_id().unwrap();
    let (open, batch) = OpenTurn::open(next, WORKER, None, &pending).unwrap();
    store.apply(&batch).unwrap();
    let end = ReportedEnd {
        agent_turn: None,
        outcome: Outcome::Completed,
    };
    let Settlement::Completed(proof) = open.settle(&end) else {
        panic!("completes")
    };
    store
        .apply(&proof.acknowledge(&store.offered_in(next).unwrap()).unwrap())
        .unwrap();
    for mail in pending {
        let row = store.mail(mail.id()).unwrap().unwrap().row();
        assert_eq!(row.state, MailState::Acknowledged(next));
        assert!(row.redelivered);
    }
}

fn turn_of(store: &Store, turn: TurnId) -> TurnRow {
    store.turn(turn).unwrap().unwrap().1
}

#[test]
fn killed_after_the_offer_commit() {
    let (_dir, store) = killed_after("offer");
    recovers(store, None);
}

#[test]
fn killed_after_a_failed_write() {
    let (_dir, store) = killed_after("write_failed");
    recovers(store, None);
}

#[test]
fn killed_after_the_bind() {
    let (_dir, store) = killed_after("bind");
    recovers(store, Some("turn-abc"));
}

#[test]
fn recovery_with_no_open_turn_changes_nothing() {
    let (_dir, path) = setup();
    let mut store = Store::open(&path).unwrap();
    let ended = store
        .abandon_open_turns(AbandonCause::DaemonRestarted)
        .unwrap();
    assert_eq!(ended, []);
    assert!(
        store
            .pending_for(WORKER)
            .unwrap()
            .iter()
            .all(|m| !m.row().redelivered)
    );
}
