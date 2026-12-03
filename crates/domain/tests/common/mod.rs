//! A model of the store's write rule, used by the tests: a batch applies all or nothing, each
//! row must hold exactly the values its change names as previous, a worker has at most one open
//! turn, and a turn may not end while a mail is still offered in it.

#![allow(dead_code)]

use std::collections::BTreeMap;

use descant_domain::batch::{Batch, MailRow, TurnRow};
use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, TurnId};
use descant_domain::mail::{Mail, MailState};
use descant_domain::turn::OpenTurn;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Store {
    pub mails: BTreeMap<MailId, MailRow>,
    pub turns: BTreeMap<TurnId, (ParticipantId, TurnRow)>,
}

/// Why the model store refused a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    TurnRow(TurnId),
    MailRow(MailId),
    SecondOpenTurn(ParticipantId),
    MailLeftOffered(MailId),
}

impl Store {
    pub fn apply(&mut self, batch: &Batch) -> Result<(), Refused> {
        let mut next = self.clone();
        if let Some(change) = batch.turn() {
            let current = self.turns.get(&change.turn()).cloned();
            let expected = match change.previous() {
                TurnRow::Absent => None,
                row => Some((change.participant(), row.clone())),
            };
            if current != expected {
                return Err(Refused::TurnRow(change.turn()));
            }
            next.turns
                .insert(change.turn(), (change.participant(), change.next().clone()));
        }
        for change in batch.mails() {
            if self.mails.get(&change.mail()).copied() != change.previous() {
                return Err(Refused::MailRow(change.mail()));
            }
            next.mails.insert(change.mail(), change.next());
        }
        for (participant, open) in next.open_counts() {
            if open > 1 {
                return Err(Refused::SecondOpenTurn(participant));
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
            TurnRow::Absent | TurnRow::Completed | TurnRow::Unfinished(_) => None,
        }
    }
}
