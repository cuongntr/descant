//! A model of the store's write rule. These tests use it, and so does the store's differential
//! test (through `#[path]`), which checks that SQLite refuses exactly what this refuses, for the
//! same reason. The checks run in the order `crates/store/src/write.rs` documents: a turn's row
//! must hold exactly its change's previous row, a turn opens only for a worker that has no
//! other open turn, each mail's row must hold exactly its change's previous row, a turn opens
//! with every mail pending for its worker, and no mail stays offered in a turn that is not
//! open. A batch applies all or nothing.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use descant_domain::batch::{Batch, MailRow, Refused, TurnRow};
use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, TurnId};
use descant_domain::mail::{Mail, MailState};
use descant_domain::turn::OpenTurn;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    pub mails: BTreeMap<MailId, MailRow>,
    pub turns: BTreeMap<TurnId, (ParticipantId, TurnRow)>,
    /// Participants that are workers; any other (the Human) has no turns.
    pub workers: BTreeSet<ParticipantId>,
}

/// Participants 1 and 3 are workers; 2 is the Human.
impl Default for Store {
    fn default() -> Self {
        Self {
            mails: BTreeMap::new(),
            turns: BTreeMap::new(),
            workers: [ParticipantId::new(1), ParticipantId::new(3)].into(),
        }
    }
}

impl Store {
    pub fn apply(&mut self, batch: &Batch) -> Result<(), Refused> {
        let mut next = self.clone();
        if let Some(change) = batch.turn() {
            let current = self.turns.get(&change.turn()).cloned();
            let expected = change
                .previous()
                .map(|row| (change.participant(), row.clone()));
            if current != expected {
                return Err(Refused::TurnRow(change.turn()));
            }
            next.turns
                .insert(change.turn(), (change.participant(), change.next().clone()));
        }
        let opened = batch
            .turn()
            .filter(|change| change.previous().is_none())
            .map(descant_domain::batch::TurnChange::participant);
        if let Some(worker) = opened
            && !self.workers.contains(&worker)
        {
            return Err(Refused::NotAWorker(worker));
        }
        for (participant, open) in next.open_counts() {
            if open > 1 {
                return Err(Refused::SecondOpenTurn(participant));
            }
        }
        for change in batch.mails() {
            if next.mails.get(&change.mail()).copied() != Some(change.previous()) {
                return Err(Refused::MailRow(change.mail()));
            }
            next.mails.insert(change.mail(), change.next());
        }
        if let Some(worker) = opened {
            let left = next
                .mails
                .iter()
                .find(|(_, row)| row.recipient == worker && row.state == MailState::Recorded);
            if let Some((id, _)) = left {
                return Err(Refused::PendingLeftBehind(*id));
            }
        }
        for (id, row) in &next.mails {
            if let MailState::Offered(turn) = row.state
                && !matches!(next.turns.get(&turn), Some((_, TurnRow::Open(_))))
            {
                return Err(Refused::MailLeftOffered(*id));
            }
        }
        *self = next;
        Ok(())
    }

    fn open_counts(&self) -> BTreeMap<ParticipantId, usize> {
        let mut counts = BTreeMap::new();
        for (participant, row) in self.turns.values() {
            if matches!(row, TurnRow::Open(_)) {
                *counts.entry(*participant).or_default() += 1;
            }
        }
        counts
    }

    /// Records a new mail, as the store's send does.
    pub fn record(&mut self, id: MailId, recipient: ParticipantId) {
        assert!(!self.mails.contains_key(&id), "{id:?} recorded twice");
        self.mails.insert(id, MailRow::recorded(recipient));
    }

    pub fn mail(&self, id: MailId) -> Mail {
        Mail::restore(id, self.mails[&id])
    }

    pub fn where_state(&self, keep: impl Fn(&MailRow) -> bool) -> Vec<Mail> {
        self.mails
            .iter()
            .filter(|(_, row)| keep(row))
            .map(|(id, row)| Mail::restore(*id, *row))
            .collect()
    }

    pub fn offered_in(&self, turn: TurnId) -> Vec<Mail> {
        self.where_state(|row| row.state == MailState::Offered(turn))
    }

    pub fn pending_for(&self, participant: ParticipantId) -> Vec<Mail> {
        self.where_state(|row| row.state == MailState::Recorded && row.recipient == participant)
    }

    /// The open turn as the store holds it.
    pub fn open_turn(&self, turn: TurnId) -> OpenTurn {
        let (participant, row) = &self.turns[&turn];
        let TurnRow::Open(agent) = row else {
            panic!("{turn:?} is not open")
        };
        OpenTurn::restore(turn, *participant, agent.clone())
    }

    pub fn agent_turn(&self, turn: TurnId) -> Option<AgentTurnId> {
        match &self.turns[&turn].1 {
            TurnRow::Open(agent) => agent.clone(),
            TurnRow::Completed | TurnRow::Unfinished(_) => None,
        }
    }
}
