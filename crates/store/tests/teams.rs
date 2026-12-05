//! Founding teams and finding a call's participant (FEAT-002/WP-007): the facts the daemon
//! gives `domain::authorize`.

use descant_domain::authorize::{Member, Membership};
use descant_domain::ids::{ParticipantId, ParticipantKind};
use descant_domain::score::RoleName;
use descant_store::Store;

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("descant.db")).unwrap();
    (dir, store)
}

#[test]
fn founding_adds_the_human_in_the_founders_role_and_keeps_the_score() {
    let (_dir, mut store) = store();
    let (team, human) = store
        .found_team("pair", "lead-peer", "the score's text", "lead")
        .unwrap();
    assert_eq!(
        store.members(team).unwrap(),
        [Member {
            id: human,
            role: RoleName::new("lead").unwrap(),
            kind: ParticipantKind::Human,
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
    store.found_team("pair", "lead-peer", "", "lead").unwrap();
    assert!(
        store
            .found_team("pair", "advisor", "", "principal")
            .is_err()
    );
    assert_eq!(store.teams().unwrap().len(), 1);
    assert_eq!(store.human_memberships().unwrap().len(), 1);
}

#[test]
fn a_worker_is_found_by_its_credential_and_only_a_worker() {
    let (_dir, mut store) = store();
    let (team, human) = store.found_team("pair", "lead-peer", "", "lead").unwrap();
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
