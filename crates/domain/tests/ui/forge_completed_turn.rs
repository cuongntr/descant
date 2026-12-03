// Another crate tries to build the proof that a turn completed without settling one.
use descant_domain::ids::{ParticipantId, TurnId};
use descant_domain::turn::{CompletedTurn, OpenTurn};

fn main() {
    let turn = OpenTurn::restore(TurnId::new(1), ParticipantId::new(1), None);
    let _proof = CompletedTurn { turn };
}
