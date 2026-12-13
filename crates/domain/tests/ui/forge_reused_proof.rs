// A proof is used once: acknowledging consumes it.
use descant_domain::ids::{ParticipantId, TurnId};
use descant_domain::turn::{OpenTurn, Outcome, ReportedEnd, Settlement};

fn main() {
    let turn = OpenTurn::restore(TurnId::new(1), ParticipantId::new(1), None);
    let end = ReportedEnd { agent_turn: None, outcome: Outcome::Completed, failure: None };
    if let Settlement::Completed(proof) = turn.settle(&end) {
        let _first = proof.acknowledge(&[]);
        let _second = proof.acknowledge(&[]);
    }
}
