//! A model of the store's write rule. These tests use it, and so does the store's differential
//! test (through `#[path]`), which checks that SQLite refuses exactly what this refuses, for the
//! same reason. The checks run in the order `crates/store/src/write.rs` documents: a turn's row
//! must hold exactly its change's previous row (participant and session included), a turn opens
//! only for a worker, or for the participant its session attends, that has no other open turn,
//! each mail's row must hold exactly its change's previous row, a turn opens with every mail
//! pending for its participant, and no mail stays offered in a turn that is not open. A batch
//! applies all or nothing. A change of attendance applies its batches, then leaves no turn open
//! for a session that no longer attends its participant.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use descant_domain::batch::{Batch, MailRow, Refused, TurnRow};
use descant_domain::ids::{AgentTurnId, MailId, ParticipantId, SessionId, TurnId};
use descant_domain::mail::{Mail, MailState};
use descant_domain::turn::{AbandonCause, OpenTurn, UnfinishedReason};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    pub mails: BTreeMap<MailId, MailRow>,
    pub turns: BTreeMap<TurnId, (ParticipantId, TurnRow)>,
    /// Participants that are workers; any other is the Human's.
    pub workers: BTreeSet<ParticipantId>,
    /// The session each turn was opened for; absent for a worker's.
    pub turn_sessions: BTreeMap<TurnId, SessionId>,
    /// The session attending each Human's participant that one attends.
    pub attended: BTreeMap<ParticipantId, SessionId>,
}

/// Participants 1 and 3 are workers; 2 is the Human.
impl Default for Store {
    fn default() -> Self {
        Self {
            mails: BTreeMap::new(),
            turns: BTreeMap::new(),
            workers: [ParticipantId::new(1), ParticipantId::new(3)].into(),
            turn_sessions: BTreeMap::new(),
            attended: BTreeMap::new(),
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
            let session = self.turn_sessions.get(&change.turn()).copied();
            if current != expected || (current.is_some() && session != change.session()) {
                return Err(Refused::TurnRow(change.turn()));
            }
            next.turns
                .insert(change.turn(), (change.participant(), change.next().clone()));
            if let Some(session) = change.session() {
                next.turn_sessions.insert(change.turn(), session);
            }
        }
        let opening = batch.turn().filter(|change| change.previous().is_none());
        if let Some(change) = opening {
            let owner = change.participant();
            match change.session() {
                None if !self.workers.contains(&owner) => {
                    return Err(Refused::NotAWorker(owner));
                }
                Some(session) if self.attended.get(&owner) != Some(&session) => {
                    return Err(Refused::NotAttended(owner));
                }
                None | Some(_) => {}
            }
        }
        let opened = opening.map(descant_domain::batch::TurnChange::participant);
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

    /// Makes `session` attend `participant` (a Human's) or nothing, after applying `ending`; as
    /// `Store::attend` does, all or nothing.
    pub fn attend(
        &mut self,
        session: SessionId,
        participant: Option<ParticipantId>,
        ending: &[Batch],
    ) -> Result<(), Refused> {
        let mut next = self.clone();
        // The sessions that stop attending: this one, and the one it replaces.
        let replaced = participant
            .and_then(|p| self.attended.get(&p).copied())
            .filter(|other| *other != session);
        // This session leaves only what it attends now, if that is not `participant`.
        let current = self
            .attended
            .iter()
            .find_map(|(p, s)| (*s == session).then_some(*p));
        let moves = current.is_some() && current != participant;
        let leaving: Vec<SessionId> = moves
            .then_some(session)
            .into_iter()
            .chain(replaced)
            .collect();
        for batch in ending {
            next.left_behind(batch, &leaving)?;
            next.apply(batch)?;
        }
        next.attended.retain(|_, s| *s != session);
        if let Some(p) = participant {
            next.attended.insert(p, session);
        }
        next.attendance_holds()?;
        *self = next;
        Ok(())
    }

    /// `batch` ends, unfinished because the session left, a turn still open for a session in
    /// `leaving`; as the store's write rule checks it.
    pub fn left_behind(&self, batch: &Batch, leaving: &[SessionId]) -> Result<(), Refused> {
        let left = TurnRow::Unfinished(UnfinishedReason::Abandoned(AbandonCause::SessionLeft));
        let Some(change) = batch.turn() else {
            return Err(Refused::NotLeftBehind(None));
        };
        let open = matches!(self.turns.get(&change.turn()), Some((_, TurnRow::Open(_))));
        let session = self.turn_sessions.get(&change.turn());
        if *change.next() == left && open && session.is_some_and(|s| leaving.contains(s)) {
            Ok(())
        } else {
            Err(Refused::NotLeftBehind(Some(change.turn())))
        }
    }

    /// No turn is open for a session that does not attend its participant.
    fn attendance_holds(&self) -> Result<(), Refused> {
        for (turn, (participant, row)) in &self.turns {
            if let (TurnRow::Open(_), Some(session)) = (row, self.turn_sessions.get(turn))
                && self.attended.get(participant) != Some(session)
            {
                return Err(Refused::OpenTurnLeft(*turn));
            }
        }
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
        OpenTurn::restore_for(
            turn,
            *participant,
            self.turn_sessions.get(&turn).copied(),
            agent.clone(),
        )
    }

    pub fn agent_turn(&self, turn: TurnId) -> Option<AgentTurnId> {
        match &self.turns[&turn].1 {
            TurnRow::Open(agent) => agent.clone(),
            TurnRow::Completed | TurnRow::Unfinished(_) => None,
        }
    }
}
