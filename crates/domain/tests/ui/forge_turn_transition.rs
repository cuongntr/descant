// Another crate tries to build a turn transition marking a turn completed.
use descant_domain::ids::{ParticipantId, TurnId};
use descant_domain::turn::{TurnChange, TurnTransition};

fn main() {
    let _t = TurnTransition {
        turn: TurnId::new(1),
        participant: ParticipantId::new(1),
        change: TurnChange::Completed,
    };
}
