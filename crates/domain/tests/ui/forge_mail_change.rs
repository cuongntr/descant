// Another crate tries to build a change acknowledging a mail.
use descant_domain::batch::{MailChange, MailRow};
use descant_domain::ids::{MailId, ParticipantId, TurnId};
use descant_domain::mail::MailState;

fn main() {
    let row = MailRow {
        recipient: ParticipantId::new(1),
        state: MailState::Acknowledged(TurnId::new(1)),
        redelivered: false,
    };
    let _change = MailChange { mail: MailId::new(1), previous: None, next: row };
}
