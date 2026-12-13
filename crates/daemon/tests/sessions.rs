//! Attended sessions over the control channel (FEAT-003/WP-002): a call that carries a session
//! instead of a credential, registration, attendance, takeover and a session's end, and the
//! daemon killed around a change of attendance. The registration key is written here, as setup
//! will write it. The daemon runs in this test binary.

use std::path::PathBuf;

use descant_domain::ids::{AgentTurnId, ClientId, ParticipantId, SessionId, TeamId};
use descant_domain::mail::{Body, Label};
use descant_domain::turn::{OpenTurn, Outcome, ReportedEnd, Settlement};
use descant_protocol::StateDir;
use descant_store::{NewMail, RecordKind, Store, StoreError};
use serde_json::{Value, json};

mod common;

use common::{Connection, Daemon};

/// Not a test of its own: the daemon, when this binary is run by [`Daemon::start`].
#[test]
fn daemon_helper() {
    common::run_if_helper();
}

const SCORE: &str = "descant_score = 1\nfounder = \"lead\"\n[roles.lead]\n\
    may_message = [\"peer\"]\nmay_start = [\"peer\"]\n[roles.peer]\nmay_message = [\"lead\"]\n";

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct World {
    _dir: tempfile::TempDir,
    state: StateDir,
    project: PathBuf,
    /// The test's `claude`: a process whose program is named `claude`, standing for the
    /// Claude Code process of the sessions [`Session::hook`] names.
    claude: std::process::Child,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.claude.kill();
        let _ = self.claude.wait();
    }
}

thread_local! {
    /// The pid of this test's `claude`.
    static CLAUDE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::at(dir.path().join("state"));
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let project = project.canonicalize().unwrap();
        let script = dir.path().join("claude");
        // The shell is the process named `claude`; a short sleep left behind when it is killed
        // ends soon, and holds none of the test's output.
        std::fs::write(&script, "#!/bin/sh\nwhile :; do sleep 1; done\n").unwrap();
        std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        // Another test's thread may fork while the script is still open for writing, which
        // makes it busy for a moment: start it again then.
        let claude = loop {
            match std::process::Command::new(&script)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                started => break started.unwrap(),
            }
        };
        CLAUDE.with(|pid| pid.set(claude.id()));
        let world = Self {
            _dir: dir,
            state,
            project,
            claude,
        };
        world.write_key(KEY);
        world
    }

    /// Writes the registration key as setup will: private, in the state directory.
    fn write_key(&self, key: &str) {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let _ = std::fs::DirBuilder::new()
            .mode(0o700)
            .create(self.state.root());
        let _ = std::fs::remove_file(self.state.attended_key());
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.state.attended_key())
            .unwrap();
        std::io::Write::write_all(&mut file, format!("{key}\n").as_bytes()).unwrap();
    }

    fn store(&self) -> Store {
        Store::open(&self.state.database()).unwrap()
    }

    /// The team `name` the Human founds from the command line.
    fn found(&self, c: &mut Connection, daemon: &Daemon, name: &str) -> (TeamId, ParticipantId) {
        let answer = c.call(
            "team.found",
            &json!({"credential": daemon.human_credential(), "score": "crew",
                "score_text": SCORE, "directory": self.project, "name": name}),
        );
        assert_eq!(answer["result"]["team"], name, "{answer}");
        let store = self.store();
        let team = store
            .teams()
            .unwrap()
            .into_iter()
            .find(|t| t.name == name)
            .unwrap()
            .id;
        (
            team,
            ParticipantId::new(answer["result"]["participant"].as_u64().unwrap()),
        )
    }

    fn attendance(&self, team: TeamId) -> Vec<String> {
        self.store()
            .records(team)
            .unwrap()
            .into_iter()
            .filter(|r| r.kind == RecordKind::Attendance)
            .map(|r| r.detail)
            .collect()
    }
}

/// A session as its hooks, server or extension name it.
#[derive(Clone)]
struct Session {
    key: String,
    agent: &'static str,
    id: Option<String>,
    process: Option<u32>,
}

impl Session {
    fn hook(id: &str) -> Self {
        Self {
            key: KEY.into(),
            agent: "claude-code",
            id: Some(id.into()),
            process: Some(CLAUDE.with(std::cell::Cell::get)),
        }
    }

    fn codex(id: &str) -> Self {
        Self {
            key: KEY.into(),
            agent: "codex",
            id: Some(id.into()),
            process: None,
        }
    }

    fn params(&self, mut args: Value) -> Value {
        let mut session = json!({"key": self.key, "agent": self.agent, "directory": "/work"});
        if let Some(id) = &self.id {
            session["session_id"] = json!(id);
        }
        if let Some(pid) = self.process {
            session["process"] = json!(pid);
        }
        args["session"] = session;
        args
    }

    fn call(&self, c: &mut Connection, method: &str, args: Value) -> Value {
        c.call(method, &self.params(args))
    }

    fn attend(&self, c: &mut Connection, team: &str) -> Value {
        self.call(c, "team.attend", json!({"team": team}))
    }

    fn send(&self, c: &mut Connection, body: &str) -> Value {
        self.call(
            c,
            "send",
            json!({"to": "peer", "client_id": body, "body": body}),
        )
    }
}

fn refusal(answer: &Value) -> &str {
    answer["error"]["data"]["refusal"]
        .as_str()
        .unwrap_or_else(|| panic!("not refused: {answer}"))
}

fn session_of(answer: &Value) -> SessionId {
    SessionId::new(
        answer["result"]["session"]
            .as_u64()
            .unwrap_or_else(|| panic!("{answer}")),
    )
}

#[test]
fn a_session_without_the_key_is_not_registered() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    world.found(&mut c, &daemon, "crew");
    let mut wrong = Session::codex("a");
    wrong.key = "not the key".into();
    let answer = wrong.call(&mut c, "session.register", json!({}));
    assert_eq!(refusal(&answer), "not_registered", "{answer}");

    let session = Session::codex("a");
    assert_eq!(session.attend(&mut c, "crew")["result"]["attends"], "crew");
    // A key removed since registers nothing and acts for no one.
    std::fs::remove_file(world.state.attended_key()).unwrap();
    for answer in [
        session.call(&mut c, "session.register", json!({})),
        session.send(&mut c, "hello"),
    ] {
        assert_eq!(refusal(&answer), "not_registered", "{answer}");
    }
    world.write_key("a new key");
    let answer = session.send(&mut c, "hello");
    assert_eq!(refusal(&answer), "not_registered", "{answer}");
    // Neither the Human's credential nor a session with a credential besides.
    let mut both = session.params(json!({"to": "peer", "client_id": "x", "body": "b"}));
    both["credential"] = json!(daemon.human_credential());
    assert_eq!(refusal(&c.call("send", &both)), "not_registered");
    // A session of a process that does not run cannot be named.
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let pid = gone.id();
    gone.wait().unwrap();
    let mut session = Session::hook("b");
    session.key = "a new key".into();
    session.process = Some(pid);
    let answer = session.call(&mut c, "session.register", json!({}));
    assert_eq!(refusal(&answer), "not_registered", "{answer}");
}

#[test]
fn session_methods_are_the_sessions_and_daemon_methods_the_humans() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    world.found(&mut c, &daemon, "crew");
    let human = json!({"credential": daemon.human_credential()});
    for method in ["session.register", "session.end"] {
        assert_eq!(
            refusal(&c.call(method, &human)),
            "not_registered",
            "{method}"
        );
    }
    let mut attend = human.clone();
    attend["team"] = json!("crew");
    assert_eq!(refusal(&c.call("team.attend", &attend)), "not_registered");
    let session = Session::codex("a");
    for method in ["daemon.status", "status", "inbox"] {
        let answer = session.call(&mut c, method, json!({}));
        assert_eq!(refusal(&answer), "not_registered", "{method}: {answer}");
    }
    let answer = session.call(&mut c, "team.close", json!({"team": "crew"}));
    assert_eq!(refusal(&answer), "not_registered", "{answer}");
    let answer = session.attend(&mut c, "nobody");
    assert_eq!(refusal(&answer), "not_a_member", "{answer}");
}

/// AC-007 at the channel: each session acts only as itself, whatever the others attend.
#[test]
fn a_session_acts_only_as_itself() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (team, human) = world.found(&mut c, &daemon, "crew");
    let (a, b) = (Session::codex("a"), Session::codex("b"));
    let registered = b.call(&mut c, "session.register", json!({}));
    assert_eq!(registered["result"]["attends"], Value::Null, "{registered}");
    let answer = a.attend(&mut c, "crew");
    assert_ne!(session_of(&answer), session_of(&registered));
    // `b` attends nothing: it sends nothing and starts no one, in no team.
    for answer in [
        b.send(&mut c, "as a"),
        b.call(&mut c, "start", json!({"role": "peer", "team": "crew"})),
        b.call(
            &mut c,
            "send",
            json!({"to": "peer", "client_id": "x", "body": "b",
            "team": "crew"}),
        ),
    ] {
        assert_eq!(refusal(&answer), "not_a_member", "{answer}");
    }
    // `a` acts as the Human's participant there.
    let answer = a.call(&mut c, "team.describe", json!({}));
    assert_eq!(answer["result"]["participant"], human.get(), "{answer}");
    assert_eq!(answer["result"]["role"], "lead", "{answer}");
    assert!(
        world
            .store()
            .records(team)
            .unwrap()
            .iter()
            .all(|r| r.kind != RecordKind::Refusal)
    );
}

/// A newer session takes the older one's place; the older one's open turn ends unfinished in
/// the same transaction, its mail is pending again, and the older one is told where it was.
#[test]
fn a_newer_session_takes_the_place_and_the_older_ones_turn_ends() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (team, human) = world.found(&mut c, &daemon, "crew");
    let (old, new) = (Session::codex("old"), Session::codex("new"));
    let old_id = session_of(&old.attend(&mut c, "crew"));
    let (turn, completed) = open_turn(&world, team, human, old_id);

    let answer = new.attend(&mut c, "crew");
    assert_eq!(answer["result"]["attends"], "crew", "{answer}");
    let store = world.store();
    assert!(store.open_turn_of(human).unwrap().is_none());
    assert_eq!(store.pending_for(human).unwrap().len(), 1);
    // The completion racing the takeover settles nothing.
    let mut store = store;
    assert!(matches!(
        store.apply(&completed),
        Err(StoreError::Refused(_))
    ));
    assert_eq!(store.pending_for(human).unwrap().len(), 1);
    let ended = format!(
        "turn {} ended unfinished: the session it was opened for stopped attending; its mail is \
         offered again",
        turn.get()
    );
    assert!(
        store
            .records(team)
            .unwrap()
            .iter()
            .any(|r| r.kind == RecordKind::Abandoned && r.detail == ended),
        "{ended}"
    );
    drop(store);

    let answer = old.send(&mut c, "still here");
    assert_eq!(refusal(&answer), "not_a_member", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("`crew`"), "{message}");
    assert_eq!(
        world.attendance(team),
        [
            "session 1 (codex) attends".to_owned(),
            "session 1 (codex) was replaced by session 2 (codex)".to_owned(),
            "session 2 (codex) attends".to_owned(),
        ]
    );
    // It takes the place back by attending again.
    assert_eq!(old.attend(&mut c, "crew")["result"]["attends"], "crew");
    let answer = new.send(&mut c, "gone");
    assert_eq!(refusal(&answer), "not_a_member", "{answer}");
}

/// Opens a turn of `session`'s on `human`, with one mail pending for it, as `session.turn_start`
/// will; gives the turn and the batch that would complete it.
fn open_turn(
    world: &World,
    team: TeamId,
    human: ParticipantId,
    session: SessionId,
) -> (descant_domain::ids::TurnId, descant_domain::batch::Batch) {
    let mut store = world.store();
    let peer = store
        .members(team)
        .unwrap()
        .into_iter()
        .find(|m| m.id != human)
        .map_or(human, |m| m.id);
    store
        .send(&NewMail {
            team,
            sender: peer,
            recipient: human,
            client_id: ClientId::new("to the human"),
            body: Body::new("hello"),
            label: Label::default(),
        })
        .unwrap();
    let pending = store.pending_for(human).unwrap();
    let id = store.next_turn_id().unwrap();
    let (mut turn, batch) = OpenTurn::open_attended(id, human, session, None, &pending).unwrap();
    store.apply(&batch).unwrap();
    store
        .apply(&turn.bind(AgentTurnId::new("p1")).unwrap())
        .unwrap();
    let twin = store.open_turn_of(human).unwrap().unwrap();
    let Settlement::Completed(proof) = twin.settle(&ReportedEnd {
        agent_turn: Some(AgentTurnId::new("p1")),
        outcome: Outcome::Completed,
        failure: None,
    }) else {
        panic!("its own prompt completes it")
    };
    let offered = store.offered_in(id).unwrap();
    (id, proof.acknowledge(&offered).unwrap())
}

/// A session moving to another team leaves the first, and its turn there ends unfinished.
#[test]
fn a_session_moving_to_another_team_ends_its_turn_in_the_first() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (first, human) = world.found(&mut c, &daemon, "first");
    let (second, _) = world.found(&mut c, &daemon, "second");
    let session = Session::codex("a");
    let id = session_of(&session.attend(&mut c, "first"));
    let (_, completed) = open_turn(&world, first, human, id);
    assert_eq!(
        session.attend(&mut c, "second")["result"]["attends"],
        "second"
    );
    let mut store = world.store();
    assert!(store.open_turn_of(human).unwrap().is_none());
    assert!(matches!(
        store.apply(&completed),
        Err(StoreError::Refused(_))
    ));
    assert_eq!(store.pending_for(human).unwrap().len(), 1);
    drop(store);
    assert_eq!(
        world.attendance(first),
        [
            "session 1 (codex) attends".to_owned(),
            "session 1 (codex) stopped attending: it attends another team".to_owned(),
        ]
    );
    assert_eq!(
        world.attendance(second),
        ["session 1 (codex) attends".to_owned()]
    );
}

/// A Claude Code session started anew in its process (`/clear`) attends what the one before
/// it attended; the one before has ended. A server's call by process alone is that session's.
#[test]
fn a_session_started_anew_in_its_process_keeps_its_attendance() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (team, human) = world.found(&mut c, &daemon, "crew");
    let server = Session {
        id: None,
        ..Session::hook("unused")
    };
    // The server calls first: the session is named by its process alone.
    let first = session_of(&server.attend(&mut c, "crew"));
    // Its first hook names it by both, and it is the same session.
    let before = Session::hook("before");
    let answer = before.call(&mut c, "session.register", json!({}));
    assert_eq!(session_of(&answer), first);
    assert_eq!(answer["result"]["attends"], "crew");
    let (_, completed) = open_turn(&world, team, human, first);

    // `/clear`: a new session id in the same process.
    let after = Session::hook("after");
    let answer = after.call(&mut c, "session.register", json!({}));
    let second = session_of(&answer);
    assert_ne!(second, first);
    assert_eq!(answer["result"]["attends"], "crew", "{answer}");
    let mut store = world.store();
    assert!(store.open_turn_of(human).unwrap().is_none());
    assert!(matches!(
        store.apply(&completed),
        Err(StoreError::Refused(_))
    ));
    assert!(store.session(first).unwrap().unwrap().ended.is_some());
    drop(store);
    // The server, by process alone, now calls as the new session.
    let answer = server.call(&mut c, "team.describe", json!({}));
    assert_eq!(answer["result"]["participant"], human.get(), "{answer}");
    // A late call of the session before, from its process, names no session: it neither
    // takes the place back nor ends the new session.
    for (method, args) in [
        ("session.register", json!({})),
        ("team.attend", json!({"team": "crew"})),
        ("session.end", json!({})),
    ] {
        let answer = before.call(&mut c, method, args);
        assert_eq!(refusal(&answer), "not_registered", "{method}: {answer}");
    }
    assert_eq!(world.store().attended_by(human).unwrap(), Some(second));
    assert_eq!(
        world.attendance(team),
        [
            "session 1 (claude-code) attends".to_owned(),
            "session 1 (claude-code) was replaced by session 2 (claude-code)".to_owned(),
            "session 2 (claude-code) attends".to_owned(),
        ]
    );
}

/// A session named by its process alone and by its id alone, registered as two before a call
/// names it by both: that call joins them, the one by id attends what the other attended, and
/// the other's open turn ends unfinished.
#[test]
fn a_session_named_two_ways_apart_is_joined_once_named_by_both() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (team, human) = world.found(&mut c, &daemon, "crew");
    let server = Session {
        id: None,
        ..Session::hook("unused")
    };
    let by_process = session_of(&server.attend(&mut c, "crew"));
    let by_id = Session {
        process: None,
        ..Session::hook("a")
    };
    let joined = session_of(&by_id.call(&mut c, "session.register", json!({})));
    assert_ne!(joined, by_process);
    let (_, completed) = open_turn(&world, team, human, by_process);

    let answer = Session::hook("a").call(&mut c, "session.register", json!({}));
    assert_eq!(session_of(&answer), joined);
    assert_eq!(answer["result"]["attends"], "crew", "{answer}");
    let mut store = world.store();
    assert_eq!(store.attended_by(human).unwrap(), Some(joined));
    assert!(store.session(by_process).unwrap().unwrap().ended.is_some());
    assert!(store.open_turn_of(human).unwrap().is_none());
    assert!(matches!(
        store.apply(&completed),
        Err(StoreError::Refused(_))
    ));
    drop(store);
    // The server's calls are the joined session's now.
    let answer = server.call(&mut c, "session.register", json!({}));
    assert_eq!(session_of(&answer), joined, "{answer}");
}

/// `session.end` ends its open turn and its attendance; its later calls register anew.
#[test]
fn a_session_that_ends_leaves_its_team() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (team, human) = world.found(&mut c, &daemon, "crew");
    let session = Session::codex("a");
    let id = session_of(&session.attend(&mut c, "crew"));
    open_turn(&world, team, human, id);
    let answer = session.call(&mut c, "session.end", json!({}));
    assert_eq!(answer["result"]["attends"], Value::Null, "{answer}");
    let store = world.store();
    assert!(store.open_turn_of(human).unwrap().is_none());
    assert_eq!(store.attended_by(human).unwrap(), None);
    assert_eq!(store.pending_for(human).unwrap().len(), 1);
    assert!(
        world
            .attendance(team)
            .contains(&"session 1 (codex) ended: it ended".to_owned())
    );
}

/// `team.found` from a session founds the team in the call's directory and attends it.
#[test]
fn a_session_founds_a_team_and_attends_it() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let session = Session::codex("a");
    let answer = session.call(
        &mut c,
        "team.found",
        json!({"score": "crew", "score_text": SCORE, "directory": world.project, "name": "crew"}),
    );
    assert_eq!(answer["result"]["team"], "crew", "{answer}");
    let answer = session.call(&mut c, "session.register", json!({}));
    assert_eq!(answer["result"]["attends"], "crew", "{answer}");
}

/// A change of attendance that leaves a turn behind, as the daemon is killed around it.
#[derive(Clone, Copy, Debug)]
enum Change {
    /// A newer session takes the participant.
    Takeover,
    /// The session moves to another team.
    Move,
    /// A new session starts in the session's process (`/clear`).
    Anew,
}

/// The daemon killed just before and just after each change of attendance with a turn open:
/// before, nothing changed; after, the change, the turn's end and its record all hold, and the
/// completion of that turn settles nothing. Calls are served one at a time on the writer's
/// thread, so a completion racing the change is served before it, and completes the turn, or
/// after it, as here.
#[test]
fn a_change_of_attendance_holds_whole_or_not_at_all_across_a_kill() {
    for change in [Change::Takeover, Change::Move, Change::Anew] {
        let (before, after) = match change {
            Change::Takeover | Change::Move => ("attend", "attended"),
            Change::Anew => ("succeed", "succeeded"),
        };
        for step in [before, after] {
            killed_around(change, step, step == after);
        }
    }
}

fn killed_around(change: Change, step: &str, holds: bool) {
    let world = World::new();
    let daemon = Daemon::start_with(&world.state, &[("DESCANT_CRASH_AFTER", step)]);
    let mut c = daemon.connect();
    let (team, human) = world.found(&mut c, &daemon, "crew");
    let (_, elsewhere) = world.found(&mut c, &daemon, "elsewhere");
    let old = Session::hook("old");
    let old_id = session_of(&old.call(&mut c, "session.register", json!({})));
    let new = match change {
        Change::Takeover => Session::codex("new"),
        Change::Move => old.clone(),
        Change::Anew => Session::hook("new"),
    };
    let new_id = (!matches!(change, Change::Move | Change::Anew))
        .then(|| session_of(&new.call(&mut c, "session.register", json!({}))));
    // Attending with no turn to end passes the same crash points: attend from the store.
    world.store().attend(old_id, Some(human), &[]).unwrap();
    let (turn, completed) = open_turn(&world, team, human, old_id);

    let call = match change {
        Change::Takeover => ("team.attend", json!({"team": "crew"})),
        Change::Move => ("team.attend", json!({"team": "elsewhere"})),
        Change::Anew => ("session.register", json!({})),
    };
    let answer = c.try_call(call.0, &new.params(call.1));
    assert!(answer.is_none(), "{change:?} {step}: {answer:?}");
    daemon.wait_crashed();
    let mut store = world.store();
    let what = format!("{change:?} {step}");
    if !holds {
        assert_eq!(store.attended_by(human).unwrap(), Some(old_id), "{what}");
        let open = store.open_turn_of(human).unwrap().map(|t| t.id());
        assert_eq!(open, Some(turn), "{what}");
        assert!(
            store.session(old_id).unwrap().unwrap().ended.is_none(),
            "{what}"
        );
        return;
    }
    let attending = store.attended_by(human).unwrap();
    match change {
        Change::Takeover => assert_eq!(attending, new_id, "{what}"),
        Change::Move => {
            assert_eq!(attending, None, "{what}");
            assert_eq!(
                store.attended_by(elsewhere).unwrap(),
                Some(old_id),
                "{what}"
            );
        }
        Change::Anew => {
            assert!(attending.is_some_and(|s| s != old_id), "{what}");
            assert!(
                store.session(old_id).unwrap().unwrap().ended.is_some(),
                "{what}"
            );
        }
    }
    assert!(store.open_turn_of(human).unwrap().is_none(), "{what}");
    assert!(
        matches!(store.apply(&completed), Err(StoreError::Refused(_))),
        "{what}"
    );
    assert_eq!(store.pending_for(human).unwrap().len(), 1, "{what}");
    let ended = format!("turn {} ended unfinished", turn.get());
    assert!(
        store
            .records(team)
            .unwrap()
            .iter()
            .any(|r| r.kind == RecordKind::Abandoned && r.detail.starts_with(&ended)),
        "{what}"
    );
}

/// A session first named by its session id alone, then by both: its process names it from
/// then on, and a new session in that process keeps its attendance.
#[test]
fn a_session_named_by_id_first_is_named_by_its_process_after() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (_, human) = world.found(&mut c, &daemon, "crew");
    let by_id = Session {
        process: None,
        ..Session::hook("a")
    };
    let first = session_of(&by_id.attend(&mut c, "crew"));
    let both = Session::hook("a");
    assert_eq!(
        session_of(&both.call(&mut c, "session.register", json!({}))),
        first
    );
    let server = Session {
        id: None,
        ..Session::hook("unused")
    };
    let answer = server.call(&mut c, "session.register", json!({}));
    assert_eq!(session_of(&answer), first, "{answer}");
    let anew = Session::hook("b");
    let answer = anew.call(&mut c, "session.register", json!({}));
    assert_ne!(session_of(&answer), first);
    assert_eq!(answer["result"]["attends"], "crew", "{answer}");
    assert_eq!(
        world.store().attended_by(human).unwrap(),
        Some(session_of(&answer))
    );
}

/// A session registered by its id alone, whose process runs another named session when a call
/// first names it by both, is the session that process runs now: it takes the other's place
/// as a session started anew there does, and a late call of the other names no session.
#[test]
fn a_session_named_by_id_alone_succeeds_the_one_its_process_ran() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (team, human) = world.found(&mut c, &daemon, "crew");
    let before = Session::hook("before");
    let earlier = session_of(&before.attend(&mut c, "crew"));
    let by_id = Session {
        process: None,
        ..Session::hook("after")
    };
    let later = session_of(&by_id.call(&mut c, "session.register", json!({})));
    let (_, completed) = open_turn(&world, team, human, earlier);

    let answer = Session::hook("after").call(&mut c, "session.register", json!({}));
    assert_eq!(session_of(&answer), later);
    assert_eq!(answer["result"]["attends"], "crew", "{answer}");
    let mut store = world.store();
    assert_eq!(store.attended_by(human).unwrap(), Some(later));
    assert!(store.session(earlier).unwrap().unwrap().ended.is_some());
    assert!(store.open_turn_of(human).unwrap().is_none());
    assert!(matches!(
        store.apply(&completed),
        Err(StoreError::Refused(_))
    ));
    drop(store);
    let answer = before.call(&mut c, "session.register", json!({}));
    assert_eq!(refusal(&answer), "not_registered", "{answer}");
    let server = Session {
        id: None,
        ..Session::hook("unused")
    };
    assert_eq!(
        session_of(&server.call(&mut c, "session.register", json!({}))),
        later
    );
}

/// An attended session is given the Human's role card where it learns its team (AC-020): in
/// attending, in `team.describe`, and at each turn's start, for the agent's own instructions;
/// a session that attends no team is given none.
#[test]
fn ac_020_an_attended_session_is_given_the_humans_role_card() {
    let world = World::new();
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (_, human) = world.found(&mut c, &daemon, "crew");
    let session = Session::codex("a");
    let registered = session.call(&mut c, "session.register", json!({}));
    assert!(registered["result"]["card"].is_null(), "{registered}");

    let opening = format!(
        "You are participant {} in role `lead` of team `crew`, founded from the score `crew`.",
        human.get()
    );
    let attended = session.attend(&mut c, "crew");
    let card = attended["result"]["card"]
        .as_str()
        .unwrap_or_else(|| panic!("{attended}"));
    assert!(card.contains(&opening), "{card}");
    assert!(card.contains("`peer`"), "{card}");
    let described = session.call(&mut c, "team.describe", json!({}));
    assert_eq!(described["result"]["card"], card, "{described}");
    assert_eq!(
        described["result"]["roles"],
        json!([{"role": "lead"}, {"role": "peer"}]),
        "{described}"
    );
    let started = session.call(&mut c, "session.turn_start", json!({"agent_turn": "t1"}));
    assert_eq!(started["result"]["card"], card, "{started}");
    // The founder is given its card with the team.
    let founded = c.call(
        "team.found",
        &json!({"credential": daemon.human_credential(), "score": "crew",
            "score_text": SCORE, "directory": world.project, "name": "other"}),
    );
    let card = founded["result"]["card"]
        .as_str()
        .unwrap_or_else(|| panic!("{founded}"));
    assert!(card.contains("in role `lead` of team `other`"), "{card}");
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// AC-001 as CHG-002 amends it for Codex sessions, which list the work tools always: each work
/// call of a session is refused `work_not_allowed` before it attends any team and in a
/// conversation-only team, founded here inside a repository, which then has no repository
/// record, ref, copy, assignment or lease. A session says whether the team it attends has work
/// rules (`work`), at registration and at each turn's start, for an agent that lists the work
/// tools only then (FEAT-004/WP-014).
#[test]
fn ac_001_a_session_outside_a_team_with_work_rules_is_refused_every_work_call() {
    let world = World::new();
    git(
        &world.project,
        &["init", "--quiet", "--initial-branch=main"],
    );
    std::fs::write(world.project.join("a.txt"), "one\n").unwrap();
    git(&world.project, &["add", "a.txt"]);
    git(&world.project, &["commit", "--quiet", "--message=base"]);
    let daemon = Daemon::start(&world.state);
    let mut c = daemon.connect();
    let (talk, _) = world.found(&mut c, &daemon, "talk");
    let session = Session::codex("a");
    let refused_every_work_call = |c: &mut Connection, when: &str| {
        for (method, args) in [
            ("create_assignment", json!({"outcome": "x", "base": "HEAD"})),
            ("dispatch", json!({"assignment": 1, "to": "peer"})),
            ("assignments", json!({})),
            ("ask", json!({"assignment": 1, "text": "x"})),
            ("answer", json!({"assignment": 1, "text": "x"})),
            ("hand_back", json!({"assignment": 1, "text": "x"})),
            ("verify", json!({"assignment": 1})),
            ("decide", json!({"assignment": 1, "decision": "accept"})),
            ("abandon", json!({"assignment": 1, "reason": "x"})),
            ("reclaim", json!({"assignment": 1})),
        ] {
            let answer = session.call(c, method, args);
            assert_eq!(
                refusal(&answer),
                "work_not_allowed",
                "{when}: {method}: {answer}"
            );
        }
    };
    refused_every_work_call(&mut c, "attending nothing");
    let registered = session.call(&mut c, "session.register", json!({}));
    assert!(registered["result"].get("work").is_none(), "{registered}");

    let attended = session.attend(&mut c, "talk");
    assert!(attended["result"].get("work").is_none(), "{attended}");
    refused_every_work_call(&mut c, "in a conversation-only team");
    let started = session.call(&mut c, "session.turn_start", json!({"agent_turn": "t1"}));
    assert!(started["result"].get("work").is_none(), "{started}");
    session.call(
        &mut c,
        "session.turn_end",
        json!({"agent_turn": "t1", "outcome": "completed"}),
    );

    // A team with work rules, founded by the session, which then attends it.
    let slp = descant_score::shipped("slp").unwrap();
    let founded = session.call(
        &mut c,
        "team.found",
        json!({"score": "slp", "score_text": slp, "prompts": common::shipped_prompts("slp"),
               "directory": world.project, "name": "work"}),
    );
    assert_eq!(founded["result"]["team"], "work", "{founded}");
    let registered = session.call(&mut c, "session.register", json!({}));
    assert_eq!(registered["result"]["work"], true, "{registered}");
    let started = session.call(&mut c, "session.turn_start", json!({"agent_turn": "t2"}));
    assert_eq!(started["result"]["work"], true, "{started}");
    let listed = session.call(&mut c, "assignments", json!({}));
    assert!(listed["result"].is_object(), "{listed}");
    // Back in the conversation-only team, refused again.
    let attended = session.attend(&mut c, "talk");
    assert!(attended["result"].get("work").is_none(), "{attended}");
    refused_every_work_call(&mut c, "back in the conversation-only team");

    drop(c);
    drop(daemon);
    let store = world.store();
    assert_eq!(store.team_repository(talk).unwrap(), None);
    assert_eq!(store.assignments(talk, false, 10).unwrap(), Vec::new());
    assert_eq!(store.holding_leases(talk).unwrap(), Vec::new());
    assert!(!world.state.copy(talk.get(), 1).parent().unwrap().exists());
    assert_eq!(git(&world.project, &["for-each-ref", "refs/descant/"]), "");
}
