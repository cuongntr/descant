// Another crate tries to build a mail transition, to write an acknowledged state directly.
use descant_domain::mail::{MailState, Transition};
use descant_domain::ids::TurnId;

fn main() {
    let _t = Transition(MailState::Acknowledged(TurnId::new(1)));
}
