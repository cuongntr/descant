// What the store does with transitions: read every field, and match every state.
use descant_domain::mail::{MailState, Transition};
use descant_domain::turn::{TurnChange, TurnTransition};

fn mail_row(t: &Transition) -> (u64, u64, &'static str, Option<u64>, bool) {
    let state = match t.new_state() {
        MailState::Recorded => "recorded",
        MailState::Offered(_) => "offered",
        MailState::Acknowledged(_) => "acknowledged",
    };
    (t.mail_id().get(), t.recipient().get(), state, t.turn_id().map(|id| id.get()), t.redelivered())
}

fn turn_row(t: &TurnTransition) -> (u64, u64, String) {
    let change = match t.change() {
        TurnChange::Opened => "opened".to_owned(),
        TurnChange::Bound(agent) => format!("bound {}", agent.as_str()),
        TurnChange::Completed => "completed".to_owned(),
        TurnChange::Unfinished(reason) => format!("unfinished {reason:?}"),
    };
    (t.turn().get(), t.participant().get(), change)
}

fn main() {
    let _ = (mail_row as fn(&Transition) -> _, turn_row as fn(&TurnTransition) -> _);
}
