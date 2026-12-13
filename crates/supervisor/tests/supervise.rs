//! Supervising stand-in workers (FEAT-002/WP-009): the bounded write, the whole tree killed, a
//! reused pid left alone, and an orphan of a killed daemon found and killed.
//!
//! The stand-ins are this test binary, started again with the `stand_in` test selected and a
//! `mode=` argument. Every process they start is this binary too, so the tests need no other
//! program. Each process a test starts is killed when the test ends, also when it fails.

use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use descant_supervisor::{Identity, Recorded, Worker, WriteError};

/// Not a test of its own: a stand-in, when this binary is started by [`stand_in`].
#[test]
fn stand_in() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |key: &str| {
        args.iter()
            .find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_owned))
    };
    let Some(mode) = arg("mode") else {
        return;
    };
    let out = arg("out").map(PathBuf::from);
    match mode.as_str() {
        "ignore" | "child" => sleep(),
        "slow" => {
            std::thread::sleep(Duration::from_millis(300));
            std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
        }
        "read-1000" => {
            let mut first = [0; 1000];
            std::io::stdin().read_exact(&mut first).unwrap();
        }
        "family" => family(&out.unwrap()),
        "child-session" => {
            rustix::process::setsid().unwrap();
            sleep();
        }
        // Starts a process that has left its group and cleared its environment, which then
        // starts children like itself as fast as it can and lists each in `out`: the group's
        // signal misses them all, and only the session finds them.
        "spawner" => {
            let mut command = stand_in_command("spawn-loop", out.as_deref());
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
            command.env_clear();
            std::mem::forget(command.spawn().unwrap());
            sleep();
        }
        // Bounded, so a broken stop leaves nothing that starts processes for long.
        "spawn-loop" => {
            let mut listed = std::fs::File::create(out.unwrap()).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            for _ in 0..500 {
                if Instant::now() > until {
                    break;
                }
                let mut command = stand_in_command("brief", None);
                std::os::unix::process::CommandExt::process_group(&mut command, 0);
                command.env_clear();
                let child = command.spawn().unwrap();
                std::io::Write::write_all(&mut listed, format!("{}\n", child.id()).as_bytes())
                    .unwrap();
                std::mem::forget(child);
            }
        }
        "brief" => std::thread::sleep(Duration::from_secs(10)),
        // Leads a session, leaves a child in it, and ends.
        "lone-session" => {
            rustix::process::setsid().unwrap();
            let child = stand_in_command("child", None).spawn().unwrap();
            publish(&out.unwrap(), child.id().to_string());
            std::mem::forget(child);
            std::thread::sleep(Duration::from_millis(200));
        }
        "daemon" => {
            let worker = descant_supervisor::start(
                stand_in_command("family", Some(&out.clone().unwrap())),
                &arg("tag").unwrap(),
            )
            .unwrap();
            let leader = worker.recorded().leader;
            std::fs::write(
                out.unwrap().with_extension("leader"),
                format!("{} {} {}", leader.pid, leader.start, leader.boot),
            )
            .unwrap();
            // Killed here, never stopping its worker.
            std::mem::forget(worker);
            sleep();
        }
        other => panic!("no stand-in mode {other}"),
    }
}

/// A record of a worker that had `now`'s pid before `now` started.
fn record_before(now: Identity) -> Recorded {
    Recorded {
        tag: tag(),
        leader: Identity {
            start: now.start - 1,
            ..now
        },
    }
}

fn sleep() {
    std::thread::sleep(Duration::from_secs(300));
}

/// Starts one child of each kind that might escape a stop, writes `kind pid` for each to `out`,
/// then sleeps.
fn family(out: &Path) {
    let mut listed = String::new();
    for kind in ["plain", "group", "session", "bare"] {
        let mode = if kind == "session" {
            // Left the session; same environment.
            "child-session"
        } else {
            "child"
        };
        let mut command = stand_in_command(mode, None);
        match kind {
            // Left the group; same session and environment.
            "group" => {
                std::os::unix::process::CommandExt::process_group(&mut command, 0);
            }
            // Cleared its environment; same session.
            "bare" => {
                command.env_clear();
            }
            // "plain" is in the worker's group, session and environment.
            _ => {}
        }
        let child = command.spawn().unwrap();
        if kind == "session" {
            // Listed once it has left the session, so that only its tag can find it.
            wait_leads_session(&child);
        }
        writeln!(listed, "{kind} {}", child.id()).unwrap();
        // Never waited for: the worker's stop must find them.
        std::mem::forget(child);
    }
    publish(out, listed);
    sleep();
}

/// Writes `text` to `out` whole: to a file beside it first, then renamed, so that a reader
/// never sees part of it.
fn publish(out: &Path, text: impl AsRef<[u8]>) {
    std::fs::write(out.with_extension("tmp"), text).unwrap();
    std::fs::rename(out.with_extension("tmp"), out).unwrap();
}

/// Waits until `child` leads its own session.
fn wait_leads_session(child: &Child) {
    let pid = rustix::process::Pid::from_child(child);
    let deadline = Instant::now() + Duration::from_secs(5);
    while rustix::process::getsid(Some(pid)).ok() != Some(pid) {
        assert!(Instant::now() < deadline, "the child never led a session");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn stand_in_command(mode: &str, out: Option<&Path>) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["stand_in", "--exact", "--test-threads=1", "--nocapture"])
        .arg(format!("mode={mode}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(out) = out {
        command.arg(format!("out={}", out.display()));
    }
    command
}

/// A process started by a test, killed when the test ends.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The processes of a worker no [`Worker`] holds, swept when the test ends.
struct SweptAtEnd(Recorded);

impl Drop for SweptAtEnd {
    fn drop(&mut self) {
        let _ = descant_supervisor::sweep(std::slice::from_ref(&self.0));
    }
}

/// A process a test did not start itself, killed when the test ends if it is still the same.
struct KilledAtEnd(Identity);

impl Drop for KilledAtEnd {
    fn drop(&mut self) {
        if descant_supervisor::identity_of(self.0.pid).ok().flatten() == Some(self.0) {
            let pid = rustix::process::Pid::from_raw(self.0.pid.try_into().unwrap()).unwrap();
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

/// A tag no other test, or other run, uses.
fn tag() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!(
        "test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn start(mode: &str, out: Option<&Path>) -> Worker {
    descant_supervisor::start(stand_in_command(mode, out), &tag()).unwrap()
}

/// Waits for `path` to be written, and reads it.
fn wait_for(path: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            return text;
        }
        assert!(Instant::now() < deadline, "{} never came", path.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The `kind pid` lines a family wrote.
fn members(listed: &str) -> Vec<(String, u32)> {
    listed
        .lines()
        .map(|line| {
            let (kind, pid) = line.split_once(' ').unwrap();
            (kind.to_owned(), pid.parse().unwrap())
        })
        .collect()
}

/// Whether `identity` is a running process now.
fn running(identity: Identity) -> bool {
    descant_supervisor::identity_of(identity.pid).unwrap() == Some(identity)
        && !zombie(identity.pid)
}

/// Whether `identity` is gone, waiting a little for a killed process to end.
fn gone(identity: Identity) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while running(identity) {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// Whether `pid` has ended and waits to be reaped (Linux; elsewhere, never).
fn zombie(pid: u32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    stat.rsplit_once(')')
        .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z'))
}

fn identity(pid: u32) -> Identity {
    descant_supervisor::identity_of(pid).unwrap().unwrap()
}

const MIB: usize = 1024 * 1024;

#[test]
fn a_worker_that_does_not_read_times_the_write_out() {
    let mut worker = start("ignore", None);
    let began = Instant::now();
    let result = worker.write(&vec![b'x'; MIB], Duration::from_millis(200));
    let took = began.elapsed();
    let Err(WriteError::TimedOut { written }) = result else {
        panic!("{result:?}");
    };
    assert!(written < MIB, "{written}");
    assert!(
        took >= Duration::from_millis(200) && took < Duration::from_secs(2),
        "{took:?}"
    );
    // Part of a message is in its input: nothing more may follow it.
    assert!(matches!(
        worker.write(b"more", Duration::from_secs(1)),
        Err(WriteError::Broken)
    ));
    worker.stop().unwrap();
}

#[test]
fn a_slow_reader_is_waited_for_within_the_bound() {
    let mut worker = start("slow", None);
    worker
        .write(&vec![b'x'; MIB], Duration::from_secs(10))
        .unwrap();
    worker.stop().unwrap();
}

#[test]
fn a_worker_that_exits_mid_write_closes_it() {
    let mut worker = start("read-1000", None);
    let result = worker.write(&vec![b'x'; MIB], Duration::from_secs(10));
    let Err(WriteError::Closed { written }) = result else {
        panic!("{result:?}");
    };
    assert!((1000..MIB).contains(&written), "{written}");
    worker.stop().unwrap();
}

#[test]
fn a_stop_kills_every_process_of_the_worker_that_kept_its_session_or_its_tag() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("family");
    let worker = start("family", Some(&out));
    let leader = worker.recorded().leader;
    let family: Vec<(String, Identity)> = members(&wait_for(&out))
        .into_iter()
        .map(|(kind, pid)| (kind, identity(pid)))
        .collect();
    assert!(family.iter().all(|(_, member)| running(*member)));

    worker.stop().unwrap();
    assert!(gone(leader));
    for (kind, member) in &family {
        assert!(gone(*member), "the {kind} child survived the stop");
    }
}

#[test]
fn a_recorded_pid_that_names_another_process_now_is_never_killed() {
    // A process that is no worker, and a record of a worker that had its pid before.
    let stranger = Started(stand_in_command("child", None).spawn().unwrap());
    let now = identity(stranger.0.id());
    let before = record_before(now);
    // Its session is the test's, not one the record names; the sweep must not take the pid
    // for the worker's.
    let killed = descant_supervisor::sweep(&[before]).unwrap();
    assert_eq!(killed, []);
    assert!(running(now));
}

#[test]
fn a_reused_session_leader_pid_leaves_that_session_alone() {
    // A stranger that leads its own session, under a pid a recorded worker once had.
    let stranger = Started(stand_in_command("child-session", None).spawn().unwrap());
    let now = identity(stranger.0.id());
    wait_leads_session(&stranger.0);
    let before = record_before(now);
    assert_eq!(descant_supervisor::sweep(&[before]).unwrap(), []);
    assert!(running(now));
}

#[test]
fn an_orphan_of_a_killed_daemon_is_found_and_killed() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("family");
    let tag = tag();
    // Until the leader is known, the worker's processes are found by their tag.
    let mut cleanup = SweptAtEnd(Recorded {
        tag: tag.clone(),
        leader: Identity {
            pid: 0,
            ..identity(std::process::id())
        },
    });
    let mut daemon = stand_in_command("daemon", Some(&out));
    daemon.arg(format!("tag={tag}"));
    let mut daemon = Started(daemon.spawn().unwrap());
    let family = members(&wait_for(&out));
    let leader = wait_for(&out.with_extension("leader"));
    let [pid, start, boot] = leader.split(' ').collect::<Vec<_>>()[..] else {
        panic!("{leader}");
    };
    let leader = Identity {
        pid: pid.parse().unwrap(),
        start: start.parse().unwrap(),
        boot: boot.parse().unwrap(),
    };
    let family: Vec<Identity> = family.iter().map(|(_, pid)| identity(*pid)).collect();
    let recorded = Recorded { tag, leader };
    cleanup.0 = recorded.clone();

    // The daemon is killed; its worker and the worker's children are left running.
    daemon.0.kill().unwrap();
    daemon.0.wait().unwrap();
    assert!(running(leader));

    // The next daemon, from what it recorded.
    let killed = descant_supervisor::sweep(&[recorded]).unwrap();
    assert!(killed.contains(&leader), "{killed:?}");
    assert!(gone(leader));
    for member in family {
        assert!(gone(member), "{member:?} survived");
    }
}

#[test]
fn a_session_whose_leader_is_gone_is_not_taken_for_the_workers() {
    // The pid of a recorded leader, now the id of a stranger's session whose own leader ended.
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("member");
    let mut leader = Started(
        stand_in_command("lone-session", Some(&out))
            .spawn()
            .unwrap(),
    );
    let then = identity(leader.0.id());
    let member = identity(wait_for(&out).parse().unwrap());
    let _cleanup = KilledAtEnd(member);
    leader.0.wait().unwrap();
    let record = Recorded {
        tag: tag(),
        leader: then,
    };
    assert_eq!(descant_supervisor::sweep(&[record]).unwrap(), []);
    assert!(running(member));
}

#[test]
fn a_record_from_another_boot_names_no_process() {
    // The same pid and start, in a session the record would name, but from before a reboot.
    let stranger = Started(stand_in_command("child-session", None).spawn().unwrap());
    let now = identity(stranger.0.id());
    wait_leads_session(&stranger.0);
    let before = Recorded {
        tag: tag(),
        leader: Identity {
            boot: now.boot ^ 1,
            ..now
        },
    };
    assert_eq!(descant_supervisor::sweep(&[before]).unwrap(), []);
    assert!(running(now));
    // The same record from this boot is the worker's.
    let this_boot = Recorded {
        tag: tag(),
        leader: now,
    };
    assert_eq!(descant_supervisor::sweep(&[this_boot]).unwrap(), [now]);
    assert!(gone(now));
}

#[test]
fn a_worker_that_keeps_starting_processes_is_stopped_whole() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("spawned");
    let worker = start("spawner", Some(&out));
    let leader = worker.recorded().leader;
    while wait_for(&out).lines().count() < 20 {
        std::thread::sleep(Duration::from_millis(10));
    }
    worker.stop().unwrap();
    // Every child it listed, read once it can list no more: each one gone.
    let spawned: Vec<u32> = std::fs::read_to_string(&out)
        .unwrap()
        .lines()
        .filter_map(|line| line.parse().ok())
        .collect();
    assert!(spawned.len() >= 20);
    for pid in spawned {
        if let Some(now) = descant_supervisor::identity_of(pid).unwrap() {
            // The pid may name a newer process by now; only one of this worker's matters.
            let session =
                rustix::process::getsid(rustix::process::Pid::from_raw(pid.try_into().unwrap()));
            if session.is_ok_and(|s| s.as_raw_pid().unsigned_abs() == leader.pid) {
                assert!(gone(now), "child {pid} survived");
            }
        }
    }
}

#[test]
fn a_leader_that_ends_is_seen_while_a_process_it_left_keeps_its_output_open() {
    let mut command = Command::new("/bin/sh");
    // The background `sleep` inherits the output and keeps it open after the leader exits.
    command.args(["-c", "sleep 30 & read line; exit 0"]);
    let mut worker = descant_supervisor::start(command, &tag()).unwrap();
    let leader = worker.recorded().leader;
    assert!(!worker.leader_ended().unwrap());
    worker.write(b"go\n", Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !worker.leader_ended().unwrap() {
        assert!(Instant::now() < deadline, "the leader's end was not seen");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Not reaped by the check: the pid still names the leader, so the stop finds its session.
    assert!(worker.leader_ended().unwrap());
    assert_eq!(identity(leader.pid), leader);
    worker.stop().unwrap();
    assert!(gone(leader));
}

/// A process's program is named as the system keeps it, and no longer once it has ended.
#[test]
fn a_process_names_its_program_while_it_runs() {
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let identity = descant_supervisor::identity_of(child.id())
        .unwrap()
        .unwrap();
    // Until the child execs, the system names it as the test's thread: wait for the exec.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut named = descant_supervisor::program_of(identity).unwrap();
    while named.as_deref() != Some("sleep") && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        named = descant_supervisor::program_of(identity).unwrap();
    }
    assert_eq!(named.as_deref(), Some("sleep"));
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(descant_supervisor::program_of(identity).unwrap(), None);
}

#[test]
fn the_users_processes_running_a_program_are_found() {
    let ours = std::process::id();
    let name =
        descant_supervisor::program_of(descant_supervisor::identity_of(ours).unwrap().unwrap())
            .unwrap()
            .unwrap();
    let found = descant_supervisor::running(&name).unwrap();
    assert!(found.contains(&ours), "{name}: {found:?}");
    assert_eq!(
        descant_supervisor::running("no-such-program-x").unwrap(),
        Vec::<u32>::new()
    );
}

/// What a sweep killed, whether or not it found processes of the user it could not check.
fn killed_by(swept: Result<Vec<Identity>, descant_supervisor::SweepError>) -> Vec<Identity> {
    match swept {
        Ok(killed) => killed,
        Err(e) if e.only_unchecked() => e.killed,
        Err(e) => panic!("{e}"),
    }
}

/// A process tagged as verification run `tag` would be, started apart from any run.
fn tagged_sleep(tag: &str) -> Child {
    Command::new("sleep")
        .arg("300")
        .env(descant_supervisor::VERIFICATION_ENV, tag)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

/// FEAT-004's verification runs: a run is stopped whole, a process it left in a session of its
/// own included, and keeps the exit status of a leader that had ended; at daemon start the
/// processes of a killed daemon's runs are found by their tag alone and killed, and a process
/// of another state directory's runs is left.
#[test]
fn a_verification_is_stopped_whole_and_its_orphans_are_found_by_their_tag() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("left");
    let mut command = Command::new("sh");
    command.args([
        "-c",
        // Written whole, then moved into place, so the test never reads a part of it.
        "setsid sleep 300 & echo $! > \"$1.part\"; mv \"$1.part\" \"$1\"; exit 3",
        "sh",
        out.to_str().unwrap(),
    ]);
    let run = descant_supervisor::start_verification(command, &tag()).unwrap();
    let left = identity(wait_for(&out).trim().parse().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    while !run.ended().unwrap() {
        assert!(Instant::now() < deadline, "the run never ended");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(running(left));
    let stopped = run.stop();
    assert_eq!(stopped.status.unwrap().code(), Some(3));
    assert!(killed_by(stopped.swept).contains(&left));
    assert!(gone(left));

    let scope = tag();
    let mut orphan = tagged_sleep(&format!("{scope}-7"));
    let mut other = tagged_sleep(&format!("{scope}x-7"));
    let (orphan_id, other_id) = (identity(orphan.id()), identity(other.id()));
    let killed = killed_by(descant_supervisor::sweep_verifications(&format!(
        "{scope}-"
    )));
    assert_eq!(killed, [orphan_id]);
    let _ = orphan.wait();
    assert!(running(other_id));
    other.kill().unwrap();
    let _ = other.wait();
}
