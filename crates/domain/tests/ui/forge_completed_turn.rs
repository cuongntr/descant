// Another crate tries to build the proof that a turn completed without settling one.
use descant_domain::ids::{ParticipantId, TurnId};
use descant_domain::turn::CompletedTurn;

fn main() {
    let _proof = CompletedTurn { id: TurnId::new(1), participant: ParticipantId::new(1) };
}
