// What the store does with a batch: read every change, and match every row.
use descant_domain::batch::{Batch, MailRow, TurnRow};
use descant_domain::mail::MailState;

fn turn_row(row: &TurnRow) -> String {
    match row {
        TurnRow::Absent => "absent".to_owned(),
        TurnRow::Open(agent) => format!("open {:?}", agent.as_ref().map(|a| a.as_str())),
        TurnRow::Completed => "completed".to_owned(),
        TurnRow::Unfinished(reason) => format!("unfinished {reason:?}"),
    }
}

fn mail_row(row: MailRow) -> (u64, &'static str, Option<u64>, bool) {
    let (state, turn) = match row.state {
        MailState::Recorded => ("recorded", None),
        MailState::Offered(t) => ("offered", Some(t.get())),
        MailState::Acknowledged(t) => ("acknowledged", Some(t.get())),
    };
    (row.recipient.get(), state, turn, row.redelivered)
}

fn write(batch: &Batch) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(t) = batch.turn() {
        let (id, who) = (t.turn().get(), t.participant().get());
        out.push(format!("{id} {who} {} -> {}", turn_row(t.previous()), turn_row(t.next())));
    }
    for m in batch.mails() {
        out.push(format!("{} {:?} -> {:?}", m.mail().get(), m.previous().map(mail_row), mail_row(m.next())));
    }
    out
}

fn main() {
    let _ = write as fn(&Batch) -> Vec<String>;
}
