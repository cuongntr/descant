//! Founding teams and finding a call's participant (FEAT-002/WP-007): the facts the daemon
//! gives `domain::authorize`.

use descant_domain::authorize::{Member, Membership};
use descant_domain::ids::{ClientId, TurnId};
use descant_domain::ids::{ParticipantId, ParticipantKind};
use descant_domain::mail::{Body, Label, Mail, MailState};
use descant_domain::score::RoleName;
use descant_domain::turn::OpenTurn;
use descant_store::{
    Chosen, HumanMail, MAIL_PAGE, MailEntry, NewMail, OfferedMail, OpenMail, OpenState, Process,
    RecordKind, Sent, Store, StoreError, Worker,
};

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
            held: false,
            retries: 0,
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
            closed: false,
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
            closed: false,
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
        .add_worker(team, "peer", "claude-code", None, human, "none")
        .unwrap();
    let stopped = Worker {
        id: peer,
        team,
        role: RoleName::new("peer").unwrap(),
        agent: "claude-code".into(),
        started_by: Some(human),
        process: None,
        directory: "/work/repo".into(),
        chosen: None,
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
    store.set_stopped(peer, "it was stopped").unwrap();
    assert_eq!(store.worker(peer).unwrap(), Some(stopped));
    assert_eq!(store.worker_by_credential(&[7; 32]).unwrap(), None);
    assert!(store.set_process(human, process).is_err());
    assert!(store.set_stopped(human, "it was stopped").is_err());
}

/// The agent and model the Human named at a worker's start are kept with it (WP-026), and stand
/// for the agent the participant runs; a model needs an agent.
#[test]
fn a_worker_keeps_the_agent_and_model_it_was_started_with() {
    let (dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "", "lead", "/work/repo")
        .unwrap();
    let both = Chosen {
        agent: "pi".into(),
        model: Some("openai/gpt-6-luna:low".into()),
    };
    let agent_only = Chosen {
        agent: "codex".into(),
        model: None,
    };
    let one = store
        .add_worker(team, "peer", "claude-code", Some(&both), human, "none")
        .unwrap();
    let two = store
        .add_worker(
            team,
            "peer",
            "claude-code",
            Some(&agent_only),
            human,
            "none",
        )
        .unwrap();
    let three = store
        .add_worker(team, "peer", "claude-code", None, human, "none")
        .unwrap();
    let worker = |id| store.worker(id).unwrap().unwrap();
    assert_eq!(
        (worker(one).agent, worker(one).chosen),
        ("pi".into(), Some(both))
    );
    assert_eq!(
        (worker(two).agent, worker(two).chosen),
        ("codex".into(), Some(agent_only))
    );
    assert_eq!(
        (worker(three).agent, worker(three).chosen),
        ("claude-code".into(), None)
    );

    // Not through the store, which never writes it: the file itself refuses a model alone.
    let conn = rusqlite::Connection::open(dir.path().join("descant.db")).unwrap();
    let model_alone = conn.execute(
        "UPDATE participant SET chosen_agent = NULL WHERE id = ?1",
        [i64::try_from(one.get()).unwrap()],
    );
    assert!(model_alone.is_err(), "a model is kept only with its agent");
}

#[test]
fn the_mails_offered_in_a_turn_come_with_their_senders_and_text() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "", "lead", "/")
        .unwrap();
    let peer = store
        .add_worker(team, "peer", "claude-code", None, human, "none")
        .unwrap();
    let Sent::Recorded(mail) = store
        .send(&NewMail {
            team,
            sender: human,
            recipient: peer,
            client_id: ClientId::new("1"),
            body: Body::new("hello"),
            label: Label::default(),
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
            label: Label::default(),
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
        .add_worker(one, "peer", "claude-code", None, human_one, "none")
        .unwrap();
    let peer_two = store
        .add_worker(two, "peer", "claude-code", None, human_two, "none")
        .unwrap();
    let mut send = |team, sender, recipient, client_id: &str, body: &str| {
        let mail = NewMail {
            team,
            sender,
            recipient,
            client_id: ClientId::new(client_id),
            body: Body::new(body),
            label: Label::default(),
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
            label: Label::default(),
        },
        HumanMail {
            team: "one".into(),
            mail: second,
            from: peer_one,
            from_role: RoleName::new("peer").unwrap(),
            body: Body::new("from one"),
            label: Label::default(),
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

/// What `status` reads of a team (FEAT-002/WP-014): its participants, its mail not yet
/// acknowledged, pending and offered, its open turns, and its latest refusals, newest first.
#[test]
fn a_teams_view_holds_its_open_mail_turns_and_latest_refusals() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "", "lead", "/")
        .unwrap();
    let peer = store
        .add_worker(team, "peer", "claude-code", None, human, "none")
        .unwrap();
    let other = store
        .add_worker(team, "peer", "codex", None, human, "none")
        .unwrap();
    store.set_stopped(other, "its process ended").unwrap();
    let send = |store: &mut Store, to: ParticipantId, client: &str| {
        let mail = NewMail {
            team,
            sender: human,
            recipient: to,
            client_id: ClientId::new(client),
            body: Body::new("x"),
            label: Label::default(),
        };
        match store.send(&mail).unwrap() {
            Sent::Recorded(id) | Sent::Repeated(id) => id,
        }
    };
    let offered = send(&mut store, peer, "1");
    let waiting = send(&mut store, other, "2");
    let pending: Vec<Mail> = store.pending_for(peer).unwrap();
    let (turn, batch) = OpenTurn::open(TurnId::new(1), peer, None, &pending).unwrap();
    store.apply(&batch).unwrap();
    let queued = send(&mut store, peer, "3");
    for n in 0..25 {
        let kind = if n % 2 == 0 {
            RecordKind::Refusal
        } else {
            RecordKind::PermissionDenied
        };
        store
            .append_record(team, Some(peer), kind, &format!("refusal {n}"))
            .unwrap();
    }
    store
        .append_record(team, Some(peer), RecordKind::Stop, "not a refusal")
        .unwrap();

    let view = store.team_view(team).unwrap();
    let ids: Vec<ParticipantId> = view.participants.iter().map(|p| p.id).collect();
    assert_eq!(ids, [human, peer, other]);
    assert_eq!(view.participants[1].isolation.as_deref(), Some("none"));
    assert_eq!(
        view.participants[2].stopped_why.as_deref(),
        Some("its process ended")
    );
    assert_eq!(view.open_turns, [(peer, turn.id())]);
    assert_eq!(
        view.mail,
        [
            OpenMail {
                id: offered,
                sender: human,
                recipient: peer,
                state: OpenState::Offered(turn.id()),
                redelivered: false,
                label: Label::default(),
            },
            OpenMail {
                id: waiting,
                sender: human,
                recipient: other,
                state: OpenState::Recorded,
                redelivered: false,
                label: Label::default(),
            },
            OpenMail {
                id: queued,
                sender: human,
                recipient: peer,
                state: OpenState::Recorded,
                redelivered: false,
                label: Label::default(),
            },
        ]
    );
    let refusals: Vec<&str> = view.refusals.iter().map(|r| r.detail.as_str()).collect();
    assert_eq!(refusals.len(), 20);
    assert_eq!(refusals[0], "refusal 24");
    assert_eq!(refusals[19], "refusal 5");
}

/// Closing a team (WP-014): it is marked closed in every membership, its workers are given back
/// to be stopped, its mail and record kept; a closed team takes no process and cannot be
/// closed again; the Human's mail in it leaves the inbox.
#[test]
fn a_closed_team_takes_no_process_and_keeps_its_mail() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "", "lead", "/")
        .unwrap();
    let (open, _) = store
        .found_team("open", "lead-peer", "", "lead", "/")
        .unwrap();
    let peer = store
        .add_worker(team, "peer", "claude-code", None, human, "none")
        .unwrap();
    let mail = NewMail {
        team,
        sender: peer,
        recipient: human,
        client_id: ClientId::new("1"),
        body: Body::new("for the Human"),
        label: Label::default(),
    };
    store.send(&mail).unwrap();
    assert_eq!(store.human_mail().unwrap().len(), 1);

    let closed = store.close_team(team).unwrap();
    assert_eq!(closed.workers, [peer]);
    assert_eq!(closed.unacknowledged, 1);
    let memberships = store.human_memberships().unwrap();
    assert_eq!(
        memberships
            .iter()
            .map(|m| (m.team, m.closed))
            .collect::<Vec<_>>(),
        [(team, true), (open, false)]
    );
    assert!(store.teams().unwrap()[0].closed);
    assert_eq!(store.human_mail().unwrap(), []);
    assert_eq!(
        store.team_view(team).unwrap().mail.len(),
        1,
        "its mail is kept"
    );
    let process = Process {
        pid: 1,
        start: 1,
        boot: 1,
    };
    assert!(matches!(
        store.set_process(peer, process),
        Err(StoreError::TeamClosed)
    ));
    assert!(matches!(
        store.close_team(team),
        Err(StoreError::TeamClosed)
    ));
    let records = store.records(team).unwrap();
    assert_eq!(records.last().unwrap().kind, RecordKind::Close);
}

/// The Human's mail stays recorded in Phase 1, so a team's view gives only its latest 20, and
/// says that older is left out; mail to a worker is given whole.
#[test]
fn a_teams_view_gives_the_humans_latest_unread_mail_only() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "", "lead", "/")
        .unwrap();
    let peer = store
        .add_worker(team, "peer", "claude-code", None, human, "none")
        .unwrap();
    let send = |store: &mut Store, from: ParticipantId, to: ParticipantId, client: String| {
        let mail = NewMail {
            team,
            sender: from,
            recipient: to,
            client_id: ClientId::new(client),
            body: Body::new("x"),
            label: Label::default(),
        };
        match store.send(&mail).unwrap() {
            Sent::Recorded(id) | Sent::Repeated(id) => id,
        }
    };
    let mut to_human = Vec::new();
    for n in 0..20 {
        to_human.push(send(&mut store, peer, human, format!("h{n}")));
    }
    let view = store.team_view(team).unwrap();
    assert_eq!(view.mail.len(), 20);
    assert!(!view.older_human_mail);

    for n in 20..25 {
        to_human.push(send(&mut store, peer, human, format!("h{n}")));
    }
    for n in 0..30 {
        send(&mut store, human, peer, format!("w{n}"));
    }
    let view = store.team_view(team).unwrap();
    assert!(view.older_human_mail);
    let shown: Vec<_> = view
        .mail
        .iter()
        .filter(|m| m.recipient == human)
        .map(|m| m.id)
        .collect();
    assert_eq!(shown, to_human[5..]);
    assert_eq!(view.mail.iter().filter(|m| m.recipient == peer).count(), 30);
}

/// A team's mail for the terminal view (FEAT-002/WP-018): every state, newest first, a page of
/// [`MAIL_PAGE`] at a time, then the page before a mail, down to the oldest; another team's mail
/// is never in it.
#[test]
fn a_teams_mail_is_paged_newest_first_in_every_state() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "", "lead", "/")
        .unwrap();
    let (other_team, other_human) = store
        .found_team("other", "lead-peer", "", "lead", "/")
        .unwrap();
    let peer = store
        .add_worker(team, "peer", "claude-code", None, human, "none")
        .unwrap();
    let send = |store: &mut Store, team, sender, recipient, client: String| {
        let mail = NewMail {
            team,
            sender,
            recipient,
            client_id: ClientId::new(client),
            body: Body::new("x"),
            label: Label::default(),
        };
        match store.send(&mail).unwrap() {
            Sent::Recorded(id) | Sent::Repeated(id) => id,
        }
    };
    // 120 mails in the team, with another team's between them; the oldest 3 are offered in a
    // turn.
    let mut mine = Vec::new();
    let mut turn = None;
    for n in 0..120 {
        mine.push(send(&mut store, team, human, peer, format!("{n}")));
        if n % 10 == 0 {
            send(
                &mut store,
                other_team,
                other_human,
                other_human,
                format!("{n}"),
            );
        }
        if n == 2 {
            let pending: Vec<Mail> = store.pending_for(peer).unwrap();
            let (open, batch) = OpenTurn::open(TurnId::new(1), peer, None, &pending).unwrap();
            store.apply(&batch).unwrap();
            turn = Some(open.id());
        }
    }
    let turn = turn.unwrap();

    let page = MAIL_PAGE as usize;
    let latest = store.mail_page(team, None).unwrap();
    let ids: Vec<_> = latest.mails.iter().map(|m| m.id).collect();
    let expected: Vec<_> = mine.iter().rev().take(page).copied().collect();
    assert_eq!(ids, expected);
    assert!(latest.older);
    assert_eq!(
        latest.mails[0],
        MailEntry {
            id: mine[119],
            sender: human,
            recipient: peer,
            state: MailState::Recorded,
            redelivered: false,
            label: Label::default(),
        }
    );

    let second = store.mail_page(team, Some(ids[page - 1])).unwrap();
    let ids: Vec<_> = second.mails.iter().map(|m| m.id).collect();
    let expected: Vec<_> = mine.iter().rev().skip(page).take(page).copied().collect();
    assert_eq!(ids, expected);
    assert!(second.older);

    let last = store.mail_page(team, Some(ids[page - 1])).unwrap();
    let ids: Vec<_> = last.mails.iter().map(|m| m.id).collect();
    let expected: Vec<_> = mine.iter().rev().skip(2 * page).copied().collect();
    assert_eq!(ids, expected);
    assert!(!last.older, "the last page has nothing older");
    let states: Vec<_> = last.mails.iter().rev().take(4).map(|m| m.state).collect();
    assert_eq!(
        states,
        [
            MailState::Offered(turn),
            MailState::Offered(turn),
            MailState::Offered(turn),
            MailState::Recorded,
        ]
    );
    // Before the oldest mail there is none.
    let none = store.mail_page(team, Some(mine[0])).unwrap();
    assert_eq!((none.mails.len(), none.older), (0, false));
    // Exactly one page: nothing older.
    let other = store.mail_page(other_team, None).unwrap();
    assert_eq!((other.mails.len(), other.older), (12, false));
}
