//! Founding teams and finding a call's participant (FEAT-002/WP-007): the facts the daemon
//! gives `domain::authorize`.

use descant_domain::authorize::{Member, Membership};
use descant_domain::ids::{ClientId, TurnId};
use descant_domain::ids::{ParticipantId, ParticipantKind};
use descant_domain::mail::{Body, Mail, MailState};
use descant_domain::score::RoleName;
use descant_domain::turn::OpenTurn;
use descant_store::{HumanMail, NewMail, OfferedMail, Process, Sent, Store, Worker};

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("descant.db")).unwrap();
    (dir, store)
}

#[test]
fn founding_adds_the_human_in_the_founders_role_and_keeps_the_score() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "the score's text", "lead", "/")
        .unwrap();
    assert_eq!(
        store.members(team).unwrap(),
        [Member {
            id: human,
            role: RoleName::new("lead").unwrap(),
            kind: ParticipantKind::Human,
            started_by: None,
        }]
    );
    assert_eq!(
        store.score_text(team).unwrap().as_deref(),
        Some("the score's text")
    );
    assert_eq!(
        store.human_memberships().unwrap(),
        [Membership {
            team,
            name: "pair".into(),
            participant: human,
        }]
    );
}

#[test]
fn a_name_taken_founds_nothing() {
    let (_dir, mut store) = store();
    store
        .found_team("pair", "lead-peer", "", "lead", "/")
        .unwrap();
    assert!(
        store
            .found_team("pair", "advisor", "", "principal", "/")
            .is_err()
    );
    assert_eq!(store.teams().unwrap().len(), 1);
    assert_eq!(store.human_memberships().unwrap().len(), 1);
}

#[test]
fn a_worker_is_found_by_its_credential_and_only_a_worker() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "", "lead", "/")
        .unwrap();
    let worker = store
        .add_participant(team, "peer", ParticipantKind::Worker)
        .unwrap();
    let other = store
        .add_participant(team, "peer", ParticipantKind::Worker)
        .unwrap();
    store.set_credential_hash(worker, &[7; 32]).unwrap();
    assert_eq!(
        store.worker_by_credential(&[7; 32]).unwrap(),
        Some(Membership {
            team,
            name: "pair".into(),
            participant: worker,
        })
    );
    assert_eq!(store.worker_by_credential(&[8; 32]).unwrap(), None);
    // No two participants share a credential, and the Human has none of its own here.
    assert!(store.set_credential_hash(other, &[7; 32]).is_err());
    assert!(store.set_credential_hash(human, &[9; 32]).is_err());
    assert!(
        store
            .set_credential_hash(ParticipantId::new(99), &[9; 32])
            .is_err()
    );
    assert_eq!(store.worker_by_credential(&[9; 32]).unwrap(), None);
}

#[test]
fn a_worker_runs_in_its_teams_directory_and_its_process_comes_and_goes() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "", "lead", "/work/repo")
        .unwrap();
    let peer = store
        .add_worker(team, "peer", "claude-code", human)
        .unwrap();
    let stopped = Worker {
        id: peer,
        team,
        role: RoleName::new("peer").unwrap(),
        agent: "claude-code".into(),
        started_by: Some(human),
        process: None,
        directory: "/work/repo".into(),
    };
    assert_eq!(store.worker(peer).unwrap(), Some(stopped.clone()));
    assert_eq!(store.worker(human).unwrap(), None);
    assert_eq!(store.running_workers().unwrap(), []);

    // The largest values each column holds: a macOS start time, a full boot id.
    let process = Process {
        pid: 4_194_304,
        start: 1_796_000_000_000_000,
        boot: u128::MAX - 1,
    };
    store.set_credential_hash(peer, &[7; 32]).unwrap();
    store.set_process(peer, process).unwrap();
    let running = Worker {
        process: Some(process),
        ..stopped.clone()
    };
    assert_eq!(store.running_workers().unwrap(), [running]);
    let members = store.members(team).unwrap();
    assert_eq!(members[1].started_by, Some(human));

    // Stopped: no process, and its credential no longer names it.
    store.set_stopped(peer).unwrap();
    assert_eq!(store.worker(peer).unwrap(), Some(stopped));
    assert_eq!(store.worker_by_credential(&[7; 32]).unwrap(), None);
    assert!(store.set_process(human, process).is_err());
    assert!(store.set_stopped(human).is_err());
}

#[test]
fn the_mails_offered_in_a_turn_come_with_their_senders_and_text() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "", "lead", "/")
        .unwrap();
    let peer = store
        .add_worker(team, "peer", "claude-code", human)
        .unwrap();
    let Sent::Recorded(mail) = store
        .send(&NewMail {
            team,
            sender: human,
            recipient: peer,
            client_id: ClientId::new("1"),
            body: Body::new("hello"),
        })
        .unwrap()
    else {
        panic!("a first send records");
    };
    let pending: Vec<Mail> = store.pending_for(peer).unwrap();
    let (turn, batch) = OpenTurn::open(TurnId::new(1), peer, None, &pending).unwrap();
    store.apply(&batch).unwrap();
    assert_eq!(
        store.offered_mails(turn.id()).unwrap(),
        [OfferedMail {
            mail,
            from: human,
            from_role: RoleName::new("lead").unwrap(),
            redelivered: false,
            body: Body::new("hello"),
        }]
    );
}

#[test]
fn the_humans_mail_is_listed_across_teams_and_stays_pending() {
    let (_dir, mut store) = store();
    let (one, human_one) = store
        .found_team("one", "lead-peer", "s", "lead", "/")
        .unwrap();
    let (two, human_two) = store
        .found_team("two", "lead-peer", "s", "lead", "/")
        .unwrap();
    let peer_one = store
        .add_worker(one, "peer", "claude-code", human_one)
        .unwrap();
    let peer_two = store
        .add_worker(two, "peer", "claude-code", human_two)
        .unwrap();
    let mut send = |team, sender, recipient, client_id: &str, body: &str| {
        let mail = NewMail {
            team,
            sender,
            recipient,
            client_id: ClientId::new(client_id),
            body: Body::new(body),
        };
        match store.send(&mail).unwrap() {
            Sent::Recorded(id) | Sent::Repeated(id) => id,
        }
    };
    let first = send(two, peer_two, human_two, "a", "from two");
    send(one, human_one, peer_one, "b", "to the worker");
    let second = send(one, peer_one, human_one, "c", "from one");

    let expected = vec![
        HumanMail {
            team: "two".into(),
            mail: first,
            from: peer_two,
            from_role: RoleName::new("peer").unwrap(),
            body: Body::new("from two"),
        },
        HumanMail {
            team: "one".into(),
            mail: second,
            from: peer_one,
            from_role: RoleName::new("peer").unwrap(),
            body: Body::new("from one"),
        },
    ];
    assert_eq!(store.human_mail().unwrap(), expected);
    assert_eq!(
        store.human_mail().unwrap(),
        expected,
        "reading changes nothing"
    );
    assert_eq!(
        store.mail(first).unwrap().unwrap().row().state,
        MailState::Recorded
    );
}
