//! What the store's tests share: a team in a new file, sending, and the daemon's recovery.

#![allow(dead_code)]

use std::path::PathBuf;

use descant_domain::ids::{ClientId, MailId, ParticipantId, ParticipantKind, TeamId, TurnId};
use descant_domain::mail::{Body, Label};
use descant_domain::turn::AbandonCause;
use descant_store::{NewMail, Sent, Store};

/// A new file holding one team with the Human (participant 1) and one worker (participant 2).
#[derive(Debug)]
pub struct Fixture {
    pub dir: tempfile::TempDir,
    pub path: PathBuf,
    pub store: Store,
    pub team: TeamId,
    pub human: ParticipantId,
    pub worker: ParticipantId,
}

pub fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("descant.db");
    Fixture {
        dir,
        ..fixture_at(&path)
    }
}

/// The same team in a new file at `path`; its `dir` is an empty one of its own.
pub fn fixture_at(path: &std::path::Path) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = path.to_owned();
    let mut store = Store::open(&path).unwrap();
    let team = store.create_team("t", "lead-peer", "", "/").unwrap();
    let human = store
        .add_participant(team, "human", ParticipantKind::Human)
        .unwrap();
    let worker = store
        .add_participant(team, "lead", ParticipantKind::Worker)
        .unwrap();
    Fixture {
        dir,
        path,
        store,
        team,
        human,
        worker,
    }
}

impl Fixture {
    /// A mail from the Human, not yet sent.
    pub fn mail(&self, to: ParticipantId, client: &str, body: &str) -> NewMail {
        NewMail {
            team: self.team,
            sender: self.human,
            recipient: to,
            client_id: ClientId::new(client),
            body: Body::new(body),
            label: Label::default(),
        }
    }

    /// Sends `n` mails from the Human to the worker and returns their ids.
    pub fn send_to_worker(&mut self, n: usize) -> Vec<MailId> {
        (1..=n)
            .map(|i| {
                let mail = self.mail(self.worker, &format!("c-{i}"), &format!("mail {i}"));
                let Sent::Recorded(id) = self.store.send(&mail).unwrap() else {
                    panic!("a new client id records");
                };
                id
            })
            .collect()
    }
}

/// What the daemon does on start: every open turn ends unfinished, and its mail returns to
/// pending, marked redelivered. Returns the turns it ended.
pub fn recover(store: &mut Store) -> Vec<TurnId> {
    let mut ended = Vec::new();
    for turn in store.open_turns().unwrap() {
        let id = turn.id();
        let offered = store.offered_in(id).unwrap();
        let unfinished = turn.abandon(AbandonCause::DaemonRestarted);
        store
            .apply(&unfinished.return_batch(&offered).unwrap())
            .unwrap();
        ended.push(id);
    }
    ended
}
