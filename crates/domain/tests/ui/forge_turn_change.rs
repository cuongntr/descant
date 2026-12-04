// Another crate tries to build a change marking a turn completed.
use descant_domain::batch::{TurnChange, TurnRow};
use descant_domain::ids::{ParticipantId, TurnId};

fn main() {
    let _change = TurnChange {
        turn: TurnId::new(1),
        participant: ParticipantId::new(1),
        previous: Some(TurnRow::Open(None)),
        next: TurnRow::Completed,
    };
}
