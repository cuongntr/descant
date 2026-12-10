//! Waking idle attended sessions (FEAT-003 design, "Waking"), only while the session is idle
//! with mail pending for the Human in the team it attends, and with fewer than ten wakes given
//! since the person's last turn (decision 8). Claude Code's waiter holds `session.wait`, which
//! the daemon answers with the wake; a Codex session is woken by `codex queue`, run once per
//! wake. Kept in memory: after a restart every session is unknown and woken by nothing until it
//! shows a turn.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use descant_agents::hooks::WAKE_PREFIX;
use descant_domain::ids::SessionId;
use descant_domain::waiting::Attending;
use descant_protocol::SessionAgent;
use descant_store::{Session, Store, StoreError};
use tokio::sync::oneshot;

use crate::crash_point;
use crate::sessions::{Activity, Attended};

/// The most wakes given to a session since the person's last turn.
pub(crate) const WAKES_WITHOUT_PERSON: u32 = 10;

/// A waiter's answer: the wake's text, or `None` when it is released without one.
pub(crate) type Answer = oneshot::Receiver<Option<String>>;

/// How long `codex queue` may take before its wake is taken as unconfirmed.
const QUEUE_WITHIN: Duration = Duration::from_secs(10);

/// The waiters and wake counts of every session, in memory.
#[derive(Debug, Default)]
pub(crate) struct Wakes {
    /// Shared with the threads that run `codex queue`, which note its failure.
    sessions: Arc<Mutex<HashMap<SessionId, Waking>>>,
    next: AtomicU64,
}

/// What waking keeps of one session.
#[derive(Debug, Default)]
struct Waking {
    waiter: Option<Waiter>,
    /// The wake given, while its turn has not started and no turn of the person's came since.
    woken: Option<Woken>,
    /// The agent's id of the session's latest turn to start.
    last_turn: Option<String>,
    /// The wakes given since the person's last turn.
    wakes: u32,
    /// The marks of the wakes given whose turn has not come, newest last.
    given: Vec<String>,
    /// The `codex` a Codex session's latest call named: the one its hooks' `PATH` finds.
    program: Option<String>,
}

/// A wake given and its turn not yet started.
#[derive(Debug)]
struct Woken {
    /// The waiter it was given to; `None` for a wake `codex queue` gives.
    waiter: Option<u64>,
    /// Its mark.
    mark: String,
    /// The failure of the `codex queue` that gave it, in words.
    failed: Option<String>,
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
        lock(&self.sessions)
    }

    /// A new waiter of `session`, started by the end of `agent_turn`, which releases the one
    /// before it: its id, and its answer. `None` when a later turn of the session has started
    /// since: that turn's start released it already.
    pub(crate) fn wait(
        &self,
        session: SessionId,
        agent_turn: Option<&str>,
    ) -> Option<(u64, Answer)> {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (answer, answered) = oneshot::channel();
        let mut sessions = self.sessions();
        let waking = sessions.entry(session).or_default();
        if let (Some(turn), Some(last)) = (agent_turn, waking.last_turn.as_deref())
            && turn != last
        {
            return None;
        }
        if let Some(older) = waking.waiter.replace(Waiter { id, answer }) {
            older.release();
        }
        Some((id, answered))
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

    /// The turn `agent_turn` of `session` started, its prompt holding the wake marks `marks`:
    /// its waiter is released. A turn whose prompt holds none of the wakes given is the
    /// person's, which starts the count again and takes the place of any wake still to come;
    /// a wake's own turn ends that wake's wait, and only that one's.
    pub(crate) fn turn_started(&self, session: SessionId, agent_turn: &str, marks: &[String]) {
        let mut sessions = self.sessions();
        let waking = sessions.entry(session).or_default();
        waking.last_turn = Some(agent_turn.to_owned());
        if let Some(waiter) = waking.waiter.take() {
            waiter.release();
        }
        let before = waking.given.len();
        waking.given.retain(|given| !marks.contains(given));
        if waking.given.len() == before {
            waking.wakes = 0;
            waking.woken = None;
        } else if waking
            .woken
            .as_ref()
            .is_some_and(|woken| marks.contains(&woken.mark))
        {
            waking.woken = None;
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
            && let Some(woken) = waking.woken.take_if(|woken| woken.waiter == Some(id))
        {
            waking.wakes = waking.wakes.saturating_sub(1);
            waking.given.retain(|given| *given != woken.mark);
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
            waking.given(Some(id), mark);
        }
    }

    /// The Codex `session`'s latest call named `program` as the `codex` its `PATH` finds.
    pub(crate) fn program(&self, session: SessionId, program: &str) {
        self.sessions().entry(session).or_default().program = Some(program.to_owned());
    }

    /// Notes a wake of the Codex `session` as given, before `codex queue` runs: its text, or
    /// `None` when a wake given to it has not had its turn yet, or it has had its ten. Gives
    /// the `codex` to run, as its latest call named it.
    fn queue(&self, session: SessionId) -> Option<(String, String, Option<String>)> {
        let mut sessions = self.sessions();
        let waking = sessions.entry(session).or_default();
        // At most one wake queued until the session's next turn: one whose `codex queue`
        // failed may still have queued it.
        if waking.woken.is_some() || waking.wakes >= WAKES_WITHOUT_PERSON {
            return None;
        }
        let mark = format!("{WAKE_PREFIX}{}", nonce());
        let text = format!("Descant: new mail. ({mark})");
        waking.given(None, mark.clone());
        Some((mark, text, waking.program.clone()))
    }

    /// Runs `codex queue` for the wake `mark` of `session`, the Codex thread `thread`, under
    /// `codex_home`, on a thread of its own: once, never again for that wake. Its failure is
    /// noted for the waiting view, until the session's next turn shows whether it came.
    fn run_queue(
        &self,
        session: SessionId,
        thread: String,
        codex_home: Option<String>,
        (mark, text, program): (String, String, Option<String>),
    ) {
        let sessions = Arc::clone(&self.sessions);
        crash_point("codex_queue");
        std::thread::spawn(move || {
            let ran = codex_queue(program.as_deref(), &thread, codex_home.as_deref(), &text);
            crash_point("codex_queue_ran");
            if let Err(why) = ran {
                eprintln!(
                    "descant daemon: `codex queue` for session {}: {why}",
                    session.get()
                );
                let mut sessions = lock(&sessions);
                if let Some(woken) = sessions
                    .get_mut(&session)
                    .and_then(|waking| waking.woken.as_mut())
                    .filter(|woken| woken.mark == mark)
                {
                    woken.failed = Some(why);
                }
            }
        });
    }

    /// `session` as the waiting view shows it, given its activity.
    pub(crate) fn attending(&self, session: SessionId, activity: Option<&Activity>) -> Attending {
        let sessions = self.sessions();
        let waking = sessions.get(&session);
        match activity {
            None => Attending::Unknown,
            Some(Activity::Busy(_)) => Attending::Busy,
            Some(Activity::Idle) => match waking {
                Some(Waking {
                    woken: Some(woken), ..
                }) => match &woken.failed {
                    Some(why) => Attending::WokenUnconfirmed(why.clone()),
                    None => Attending::Woken,
                },
                Some(w) if w.wakes >= WAKES_WITHOUT_PERSON => Attending::WakesSpent,
                Some(w) if w.waiter.is_some() => Attending::Waiting,
                _ => Attending::NoWaiter,
            },
        }
    }
}

impl Waking {
    /// A wake with `mark` was given, to `waiter` or by `codex queue`: it is counted.
    fn given(&mut self, waiter: Option<u64>, mark: String) {
        self.woken = Some(Woken {
            waiter,
            mark: mark.clone(),
            failed: None,
        });
        self.wakes += 1;
        // Kept until its turn comes, for the session's life, so that turn is never taken for
        // the person's however late it comes.
        self.given.push(mark);
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Runs `codex queue --thread <thread> --message <text>` with `program`, the `codex` the
/// session's hooks found (the one the daemon's `PATH` finds when it named none), under
/// `codex_home`, in a process group of its own: `Err` with why, when it did not
/// start, exited other than 0, or gave no answer within [`QUEUE_WITHIN`], which ends the
/// group. What it wrote to stderr is waited for within the same time, so a process it left
/// behind holding stderr open holds nothing up; the group is ended then too.
fn codex_queue(
    program: Option<&str>,
    thread: &str,
    codex_home: Option<&str>,
    text: &str,
) -> Result<(), String> {
    use std::os::unix::process::CommandExt as _;
    let mut command = Command::new(program.unwrap_or(descant_agents::codex::PROGRAM));
    command
        .args(["queue", "--thread", thread, "--message", text])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0);
    match codex_home {
        Some(home) => command.env("CODEX_HOME", home),
        // Codex's own default, never the daemon's.
        None => command.env_remove("CODEX_HOME"),
    };
    let mut child = command
        .spawn()
        .map_err(|e| format!("it did not start: {e}"))?;
    let (said, heard) = std::sync::mpsc::channel();
    if let Some(mut stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = std::io::Read::read_to_string(&mut stderr, &mut text);
            let _ = said.send(text);
        });
    }
    let within = queue_within();
    let deadline = Instant::now() + within;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                let left = deadline.saturating_duration_since(Instant::now());
                let text = heard.recv_timeout(left).unwrap_or_else(|_| {
                    end_group(&child);
                    String::new()
                });
                let line = text.lines().rev().find(|l| !l.trim().is_empty());
                return Err(match line {
                    Some(line) => format!("{status}: {}", line.trim()),
                    None => status.to_string(),
                });
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                end_group(&child);
                let _ = child.wait();
                return Err(format!("no answer within {} ms", within.as_millis()));
            }
            Err(e) => return Err(format!("waiting for it: {e}")),
        }
    }
}

/// Ends the process group `child` leads, whatever of it still runs.
fn end_group(child: &std::process::Child) {
    if let Some(pid) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}

/// [`QUEUE_WITHIN`], or shorter in a test that sets `DESCANT_TEST_QUEUE_WITHIN_MS`, only in a
/// build with the `test-hooks` feature.
fn queue_within() -> Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(ms) = std::env::var("DESCANT_TEST_QUEUE_WITHIN_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
    {
        return Duration::from_millis(ms);
    }
    QUEUE_WITHIN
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

/// Wakes every session that is idle, has mail pending for the Human in the team it attends,
/// and can be woken: a Claude Code session that waits, through its waiter, and a Codex session
/// by `codex queue`. Forgets every such session that has ended. Run on the writer's thread
/// after each call, so a mail recorded, a turn ended or a waiter come is acted on in the same
/// step.
pub(crate) fn wake_due(store: &Store, attended: &Attended) -> Result<(), StoreError> {
    let mut due = attended.wakes.waiting();
    for session in attended.idle() {
        if !due.contains(&session) {
            due.push(session);
        }
    }
    for session in due {
        let open = store.session(session)?.filter(|s| s.ended.is_none());
        let Some(open) = open else {
            attended.forget(session);
            continue;
        };
        if attended.activity(session) != Some(Activity::Idle) {
            continue;
        }
        let Some(participant) = open.attends else {
            continue;
        };
        if store.pending_for(participant)?.is_empty() {
            continue;
        }
        if open.agent == SessionAgent::Codex.name() {
            queue_wake(attended, &open);
        } else {
            attended.wakes.wake(session);
        }
    }
    Ok(())
}

/// Wakes the idle Codex session `open` by `codex queue`, unless a wake of it waits for its turn
/// or it has had its ten.
fn queue_wake(attended: &Attended, open: &Session) {
    let Some(thread) = open.agent_session.clone() else {
        return;
    };
    if let Some(wake) = attended.wakes.queue(open.id) {
        attended
            .wakes
            .run_queue(open.id, thread, open.codex_home.clone(), wake);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: SessionId = SessionId::new(1);

    #[test]
    fn a_newer_waiter_releases_the_older_and_a_wake_is_counted() {
        let wakes = Wakes::default();
        let (_, mut first) = wakes.wait(S, None).unwrap();
        let (second_id, mut second) = wakes.wait(S, None).unwrap();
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
        wakes.turn_started(S, "t", &marks);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 1);
        wakes.turn_started(S, "t", &[]);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 0);
        assert_eq!(wakes.attending(S, idle), Attending::NoWaiter);
    }

    #[test]
    fn the_tenth_wake_is_the_last_until_the_persons_turn() {
        let wakes = Wakes::default();
        for _ in 0..WAKES_WITHOUT_PERSON {
            let (_, mut answer) = wakes.wait(S, None).unwrap();
            wakes.wake(S);
            let text = answer.try_recv().unwrap().unwrap();
            wakes.turn_started(S, "t", &descant_agents::hooks::wakes_in(&text));
        }
        let (_, mut answer) = wakes.wait(S, None).unwrap();
        wakes.wake(S);
        assert!(answer.try_recv().is_err(), "no eleventh wake");
        assert_eq!(
            wakes.attending(S, Some(&Activity::Idle)),
            Attending::WakesSpent
        );
        wakes.turn_started(S, "t", &[]);
        let (_, mut answer) = wakes.wait(S, None).unwrap();
        wakes.wake(S);
        assert!(answer.try_recv().unwrap().is_some());
    }

    #[test]
    fn a_wake_whose_answer_was_not_written_is_not_counted() {
        let wakes = Wakes::default();
        let (id, mut answer) = wakes.wait(S, None).unwrap();
        wakes.wake(S);
        assert!(answer.try_recv().unwrap().is_some());
        wakes.lost(S, id);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 0);
        assert_eq!(
            wakes.attending(S, Some(&Activity::Idle)),
            Attending::NoWaiter
        );
        // The next waiter is woken.
        let (_, mut answer) = wakes.wait(S, None).unwrap();
        wakes.wake(S);
        assert!(answer.try_recv().unwrap().is_some());
    }

    #[test]
    fn a_wake_is_told_apart_however_late_its_turn_comes() {
        let wakes = Wakes::default();
        let (_, mut answer) = wakes.wait(S, None).unwrap();
        wakes.wake(S);
        let late = answer.try_recv().unwrap().unwrap();
        // The person's turns and many wakes come before the first wake's turn.
        for _ in 0..1100 {
            wakes.turn_started(S, "t", &[]);
            let (_, mut answer) = wakes.wait(S, None).unwrap();
            wakes.wake(S);
            let text = answer.try_recv().unwrap().unwrap();
            wakes.turn_started(S, "t", &descant_agents::hooks::wakes_in(&text));
        }
        let (_, mut answer) = wakes.wait(S, None).unwrap();
        wakes.wake(S);
        answer.try_recv().unwrap().unwrap();
        // Two since the person's last turn.
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 2);
        wakes.turn_started(S, "t", &descant_agents::hooks::wakes_in(&late));
        assert_eq!(
            wakes.sessions().get(&S).unwrap().wakes,
            2,
            "not the person's"
        );
    }

    #[test]
    fn a_waiter_closed_after_its_wake_was_given_leaves_it_uncounted() {
        let wakes = Wakes::default();
        let (id, _answer) = wakes.wait(S, None).unwrap();
        wakes.wake(S);
        wakes.closed(S, id);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 0);
        assert_eq!(
            wakes.attending(S, Some(&Activity::Idle)),
            Attending::NoWaiter
        );
        // A newer waiter's close takes back nothing of another's.
        let (_, mut first) = wakes.wait(S, None).unwrap();
        wakes.wake(S);
        assert!(first.try_recv().unwrap().is_some());
        let (other, _) = wakes.wait(S, None).unwrap();
        wakes.closed(S, other);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 1);
    }

    #[test]
    fn a_late_wakes_turn_leaves_a_later_wake_waiting() {
        let wakes = Wakes::default();
        let (_, mut a) = wakes.wait(S, None).unwrap();
        wakes.wake(S);
        let a = a.try_recv().unwrap().unwrap();
        // The person prompts, and a later wake B is given before A's turn comes.
        wakes.turn_started(S, "p", &[]);
        let (_, mut b) = wakes.wait(S, Some("p")).unwrap();
        wakes.wake(S);
        let b = b.try_recv().unwrap().unwrap();
        wakes.turn_started(S, "a", &descant_agents::hooks::wakes_in(&a));
        // B still waits for its turn: no other wake meanwhile.
        let (_, mut c) = wakes.wait(S, Some("a")).unwrap();
        wakes.wake(S);
        assert!(c.try_recv().is_err());
        wakes.turn_started(S, "b", &descant_agents::hooks::wakes_in(&b));
        assert_eq!(c.try_recv(), Ok(None), "released by B's turn");
        let (_, mut d) = wakes.wait(S, Some("b")).unwrap();
        wakes.wake(S);
        assert!(d.try_recv().unwrap().is_some());
    }

    #[test]
    fn a_waiter_of_a_turn_a_later_one_followed_is_released_at_once() {
        let wakes = Wakes::default();
        wakes.turn_started(S, "p1", &[]);
        wakes.turn_started(S, "p2", &[]);
        assert!(wakes.wait(S, Some("p1")).is_none());
        assert!(wakes.wait(S, Some("p2")).is_some());
    }

    #[test]
    fn one_codex_wake_is_queued_until_the_sessions_next_turn() {
        let wakes = Wakes::default();
        let idle = Some(&Activity::Idle);
        wakes.program(S, "/opt/codex/bin/codex");
        let (mark, text, program) = wakes.queue(S).unwrap();
        assert!(text.contains(&mark), "{text}");
        assert_eq!(program.as_deref(), Some("/opt/codex/bin/codex"));
        assert!(wakes.queue(S).is_none(), "one at a time");
        assert_eq!(wakes.attending(S, idle), Attending::Woken);
        wakes
            .sessions()
            .get_mut(&S)
            .unwrap()
            .woken
            .as_mut()
            .unwrap()
            .failed = Some("exit status: 1".into());
        assert_eq!(
            wakes.attending(S, idle),
            Attending::WokenUnconfirmed("exit status: 1".into())
        );
        assert!(wakes.queue(S).is_none(), "never run again for the wake");
        // The wake's turn: counted, and the next wake may be queued.
        wakes.turn_started(S, "w", &descant_agents::hooks::wakes_in(&text));
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 1);
        assert!(wakes.queue(S).is_some());
    }

    #[test]
    fn a_waiter_whose_call_closed_takes_no_wake() {
        let wakes = Wakes::default();
        let (id, answer) = wakes.wait(S, None).unwrap();
        drop(answer);
        wakes.wake(S);
        assert_eq!(wakes.sessions().get(&S).unwrap().wakes, 0);
        wakes.gone(S, id);
        assert_eq!(wakes.attending(S, None), Attending::Unknown);
    }
}
