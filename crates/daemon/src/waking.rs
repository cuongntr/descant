//! Waking idle attended sessions (FEAT-003 design, "Waking"): Claude Code's waiter holds
//! `session.wait`, which the daemon answers with a wake only while the session is idle with
//! mail pending for the Human in the team it attends, and with fewer than ten wakes given since
//! the person's last turn (decision 8). Kept in memory: after a restart every session is unknown
//! and woken by nothing until it shows a turn.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use descant_agents::hooks::WAKE_PREFIX;
use descant_domain::ids::SessionId;
use descant_domain::waiting::Attending;
use descant_store::{Store, StoreError};
use tokio::sync::oneshot;

use crate::sessions::{Activity, Attended};

/// The most wakes given to a session since the person's last turn.
pub(crate) const WAKES_WITHOUT_PERSON: u32 = 10;

/// A waiter's answer: the wake's text, or `None` when it is released without one.
pub(crate) type Answer = oneshot::Receiver<Option<String>>;

/// The waiters and wake counts of every session, in memory.
#[derive(Debug, Default)]
pub(crate) struct Wakes {
    sessions: Mutex<HashMap<SessionId, Waking>>,
    next: AtomicU64,
}

/// What waking keeps of one session.
#[derive(Debug, Default)]
struct Waking {
    waiter: Option<Waiter>,
    /// The waiter a wake was given to, while that wake's turn has not started.
    woken: Option<u64>,
    /// The wakes given since the person's last turn.
    wakes: u32,
    /// The marks of the wakes given whose turn has not come, newest last.
    given: Vec<String>,
}

#[derive(Debug)]
struct Waiter {
    id: u64,
    answer: oneshot::Sender<Option<String>>,
}

impl Waiter {
    fn release(self) {
        let _ = self.answer.send(None);
    }
}

impl Wakes {
    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<SessionId, Waking>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A new waiter of `session`, which releases the one before it: its id, and its answer.
    pub(crate) fn wait(&self, session: SessionId) -> (u64, Answer) {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (answer, answered) = oneshot::channel();
        let mut sessions = self.sessions();
        let waking = sessions.entry(session).or_default();
        if let Some(older) = waking.waiter.replace(Waiter { id, answer }) {
            older.release();
        }
        (id, answered)
    }

    /// The call of `session`'s waiter `id` closed: the session has no waiter, unless a newer
    /// one took its place.
    fn gone(&self, session: SessionId, id: u64) {
        let mut sessions = self.sessions();
        if let Some(waking) = sessions.get_mut(&session)
            && waking.waiter.as_ref().is_some_and(|w| w.id == id)
        {
            waking.waiter = None;
        }
    }

    /// A turn of `session` started, its prompt holding the wake marks `marks`: its waiter is
    /// released, and a turn whose prompt holds none of the wakes given is the person's, which
    /// starts the count again.
    pub(crate) fn turn_started(&self, session: SessionId, marks: &[String]) {
        let mut sessions = self.sessions();
        let waking = sessions.entry(session).or_default();
        if let Some(waiter) = waking.waiter.take() {
            waiter.release();
        }
        waking.woken = None;
        let before = waking.given.len();
        waking.given.retain(|given| !marks.contains(given));
        if waking.given.len() == before {
            waking.wakes = 0;
        }
    }

    /// The call of `session`'s waiter `id` closed, or was answered with no wake for want of a
    /// waiter's slot: it is no longer a waiter, and a wake already given to it reached no one.
    pub(crate) fn closed(&self, session: SessionId, id: u64) {
        self.gone(session, id);
        self.lost(session, id);
    }

    /// The wake given to waiter `id` of `session` never reached it: its call closed before the
    /// answer was written. It is not counted, and the session has no waiter.
    pub(crate) fn lost(&self, session: SessionId, id: u64) {
        let mut sessions = self.sessions();
        if let Some(waking) = sessions.get_mut(&session)
            && waking.woken == Some(id)
        {
            waking.woken = None;
            waking.wakes = waking.wakes.saturating_sub(1);
            waking.given.pop();
        }
    }

    /// `session` ended: its waiter is released, and it is forgotten.
    pub(crate) fn forget(&self, session: SessionId) {
        if let Some(waking) = self.sessions().remove(&session)
            && let Some(waiter) = waking.waiter
        {
            waiter.release();
        }
    }

    /// The sessions with a waiter.
    fn waiting(&self) -> Vec<SessionId> {
        self.sessions()
            .iter()
            .filter(|(_, waking)| waking.waiter.is_some())
            .map(|(session, _)| *session)
            .collect()
    }

    /// Wakes `session` through its waiter, unless it has none or has had its ten wakes. A
    /// waiter whose call has closed takes no wake, and none is counted.
    fn wake(&self, session: SessionId) {
        let mut sessions = self.sessions();
        let Some(waking) = sessions.get_mut(&session) else {
            return;
        };
        // One wake at a time: a waiter that comes before the wake's turn starts gives no
        // second one.
        if waking.woken.is_some() || waking.wakes >= WAKES_WITHOUT_PERSON {
            return;
        }
        let Some(waiter) = waking.waiter.take() else {
            return;
        };
        let id = waiter.id;
        let mark = format!("{WAKE_PREFIX}{}", nonce());
        let text = format!("Descant: new mail for you; it is attached to this turn. ({mark})");
        if waiter.answer.send(Some(text)).is_ok() {
            waking.woken = Some(id);
            waking.wakes += 1;
            // Kept until its turn comes, for the session's life, so that turn is never taken
            // for the person's however late it comes.
            waking.given.push(mark);
        }
    }

    /// `session` as the waiting view shows it, given its activity.
    pub(crate) fn attending(&self, session: SessionId, activity: Option<&Activity>) -> Attending {
        let sessions = self.sessions();
        let waking = sessions.get(&session);
        match activity {
            None => Attending::Unknown,
            Some(Activity::Busy(_)) => Attending::Busy,
            Some(Activity::Idle) => match waking {
                Some(w) if w.woken.is_some() => Attending::Woken,
                Some(w) if w.wakes >= WAKES_WITHOUT_PERSON => Attending::WakesSpent,
                Some(w) if w.waiter.is_some() => Attending::Waiting,
                _ => Attending::NoWaiter,
            },
        }
    }
}

/// Eight random bytes in hex; the time, should the system's source fail, which only makes two
/// wakes' marks alike.
fn nonce() -> String {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_err() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        bytes = u64::try_from(now.as_nanos() & u128::from(u64::MAX))
            .unwrap_or_default()
            .to_be_bytes();
    }
    bytes.iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

/// Wakes every session that waits, is idle, and has mail pending for the Human in the team it
/// attends; forgets every waiting session that has ended. Run on the writer's thread after
/// each call, so a mail recorded, a turn ended or a waiter come is acted on in the same step.
pub(crate) fn wake_due(store: &Store, attended: &Attended) -> Result<(), StoreError> {
    for session in attended.wakes.waiting() {
        let open = store.session(session)?.filter(|s| s.ended.is_none());
        let Some(open) = open else {
            attended.wakes.forget(session);
            continue;
        };
        if attended.activity(session) != Some(Activity::Idle) {
            continue;
        }
        let Some(participant) = open.attends else {
            continue;
        };
        if !store.pending_for(participant)?.is_empty() {
            attended.wakes.wake(session);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: SessionId = SessionId::new(1);

    #[test]
    fn a_newer_waiter_releases_the_older_and_a_wake_is_counted() {
        let wakes = Wakes::default();
        let (_, mut first) = wakes.wait(S);
        let (second_id, mut second) = wakes.wait(S);
        assert_eq!(first.try_recv(), Ok(None));
        wakes.wake(S);
        let text = second.try_recv().unwrap().unwrap();
        assert!(text.contains(WAKE_PREFIX), "{text}");
        let idle = Some(&Activity::Idle);
        assert_eq!(wakes.attending(S, idle), Attending::Woken);
        // Its call closing after the wake changes nothing.
        wakes.gone(S, second_id);
        // The wake's own turn keeps the count; the person's starts it again.
        let marks = descant_agents::hooks::wakes_in(&text);
        wakes.turn_started(S, &marks);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 1);
        wakes.turn_started(S, &[]);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 0);
        assert_eq!(wakes.attending(S, idle), Attending::NoWaiter);
    }

    #[test]
    fn the_tenth_wake_is_the_last_until_the_persons_turn() {
        let wakes = Wakes::default();
        for _ in 0..WAKES_WITHOUT_PERSON {
            let (_, mut answer) = wakes.wait(S);
            wakes.wake(S);
            let text = answer.try_recv().unwrap().unwrap();
            wakes.turn_started(S, &descant_agents::hooks::wakes_in(&text));
        }
        let (_, mut answer) = wakes.wait(S);
        wakes.wake(S);
        assert!(answer.try_recv().is_err(), "no eleventh wake");
        assert_eq!(
            wakes.attending(S, Some(&Activity::Idle)),
            Attending::WakesSpent
        );
        wakes.turn_started(S, &[]);
        let (_, mut answer) = wakes.wait(S);
        wakes.wake(S);
        assert!(answer.try_recv().unwrap().is_some());
    }

    #[test]
    fn a_wake_whose_answer_was_not_written_is_not_counted() {
        let wakes = Wakes::default();
        let (id, mut answer) = wakes.wait(S);
        wakes.wake(S);
        assert!(answer.try_recv().unwrap().is_some());
        wakes.lost(S, id);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 0);
        assert_eq!(
            wakes.attending(S, Some(&Activity::Idle)),
            Attending::NoWaiter
        );
        // The next waiter is woken.
        let (_, mut answer) = wakes.wait(S);
        wakes.wake(S);
        assert!(answer.try_recv().unwrap().is_some());
    }

    #[test]
    fn a_wake_is_told_apart_however_late_its_turn_comes() {
        let wakes = Wakes::default();
        let (_, mut answer) = wakes.wait(S);
        wakes.wake(S);
        let late = answer.try_recv().unwrap().unwrap();
        // The person's turns and many wakes come before the first wake's turn.
        for _ in 0..1100 {
            wakes.turn_started(S, &[]);
            let (_, mut answer) = wakes.wait(S);
            wakes.wake(S);
            let text = answer.try_recv().unwrap().unwrap();
            wakes.turn_started(S, &descant_agents::hooks::wakes_in(&text));
        }
        let (_, mut answer) = wakes.wait(S);
        wakes.wake(S);
        answer.try_recv().unwrap().unwrap();
        // Two since the person's last turn.
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 2);
        wakes.turn_started(S, &descant_agents::hooks::wakes_in(&late));
        assert_eq!(
            wakes.sessions().get(&S).unwrap().wakes,
            2,
            "not the person's"
        );
    }

    #[test]
    fn a_waiter_closed_after_its_wake_was_given_leaves_it_uncounted() {
        let wakes = Wakes::default();
        let (id, _answer) = wakes.wait(S);
        wakes.wake(S);
        wakes.closed(S, id);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 0);
        assert_eq!(
            wakes.attending(S, Some(&Activity::Idle)),
            Attending::NoWaiter
        );
        // A newer waiter's close takes back nothing of another's.
        let (_, mut first) = wakes.wait(S);
        wakes.wake(S);
        assert!(first.try_recv().unwrap().is_some());
        let (other, _) = wakes.wait(S);
        wakes.closed(S, other);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 1);
    }

    #[test]
    fn a_waiter_whose_call_closed_takes_no_wake() {
        let wakes = Wakes::default();
        let (id, answer) = wakes.wait(S);
        drop(answer);
        wakes.wake(S);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 0);
        wakes.gone(S, id);
        assert_eq!(wakes.attending(S, None), Attending::Unknown);
    }
}
