// Another crate tries to build a batch, to write rows the rules never decided.
use descant_domain::batch::Batch;

fn main() {
    let _batch = Batch { turn: None, mails: Vec::new() };
}
