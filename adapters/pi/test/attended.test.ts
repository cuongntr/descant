// The extension's attended mode against a real daemon (FEAT-003, WP-010): the Human's own pi
// session, loaded through the loader `descant setup` writes, with a stand-in for pi's API. Its
// turns are pi's runs: `before_agent_start` gives the batch, `agent_settled` settles it; the
// waiting call wakes it when idle, or at its next settle when busy.
//
// The daemon is the `descant` binary named by DESCANT_BIN, which `cargo xtask verify` builds. A
// worker of the team runs a stand-in `claude`, which only reads its input.

import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { after, before, test } from "node:test";
import { callAs } from "../src/control.ts";

const bin = process.env["DESCANT_BIN"];
const skip = !bin && "DESCANT_BIN is not set";

interface Registered {
  name: string;
  defaultActive?: boolean;
  execute: (
    id: string,
    params: unknown,
    signal?: unknown,
    onUpdate?: unknown,
    ctx?: unknown,
  ) => Promise<{ content: { text: string }[]; isError?: boolean }>;
}

type Handler = (event: unknown, ctx: unknown) => Promise<unknown>;

interface Message {
  customType: string;
  content: string;
  display: boolean;
}

/** A pi session as the extension sees it: its API, its context, and its runs. */
class StandIn {
  readonly tools = new Map<string, Registered>();
  /** The tools declared to the model, as pi's active tool set. */
  readonly active = new Set<string>();
  readonly handlers = new Map<string, Handler>();
  readonly sent: { message: Message; options: unknown }[] = [];
  readonly id = randomUUID();
  idle = true;
  readonly ctx;
  readonly api = {
    registerTool: (tool: Registered) => {
      this.tools.set(tool.name, tool);
      if (tool.defaultActive !== false) this.active.add(tool.name);
    },
    getActiveTools: () => [...this.active],
    setActiveTools: (names: string[]) => {
      this.active.clear();
      for (const name of names) if (this.tools.has(name)) this.active.add(name);
    },
    on: (event: string, handler: Handler) => this.handlers.set(event, handler),
    sendMessage: (message: Message, options: unknown) => this.sent.push({ message, options }),
  };

  /** A session in `cwd`, where a team it founds runs its workers. */
  constructor(cwd: string = dir) {
    this.ctx = {
      sessionManager: { getSessionId: () => this.id },
      cwd,
      isIdle: () => this.idle,
    };
  }

  /** The active tools, sorted. */
  listed(): string[] {
    return [...this.active].sort();
  }

  emit(event: string, payload: object): Promise<unknown> {
    return this.handlers.get(event)!({ type: event, ...payload }, this.ctx);
  }

  async tool(name: string, params: object): Promise<Record<string, unknown>> {
    const result = await this.tools.get(name)!.execute("1", params, undefined, undefined, this.ctx);
    return { ...(JSON.parse(result.content[0]!.text) as object), isError: result.isError === true };
  }

  /** A run's start: the person's prompt, or the wake `wake` sent; gives the batch, if any. */
  async start(wake?: Message): Promise<string | undefined> {
    this.idle = false;
    const event =
      wake === undefined
        ? { messageType: "user", prompt: "go on" }
        : { messageType: "custom", message: wake };
    const result = (await this.emit("before_agent_start", event)) as { message?: Message } | undefined;
    return result?.message?.content;
  }

  /** The run's end, as pi settles it; `stop: null` gives no assistant message. */
  async settle(how: { aborted?: boolean; stop?: string | null } = {}): Promise<void> {
    if (how.stop !== null) {
      await this.emit("message_end", { message: { role: "assistant", stopReason: how.stop ?? "stop" } });
    }
    this.idle = true;
    await this.emit("agent_settled", { aborted: how.aborted ?? false });
  }

  /** A whole run; gives the batch it was given. */
  async run(how: { wake?: Message; aborted?: boolean; stop?: string | null } = {}): Promise<string | undefined> {
    const batch = await this.start(how.wake);
    await this.settle(how);
    return batch;
  }

  /** The next wake sent, within `ms`; `undefined` if none comes. */
  async wake(ms = 5_000): Promise<Message | undefined> {
    const deadline = Date.now() + ms;
    while (Date.now() < deadline) {
      const sent = this.sent.shift();
      if (sent !== undefined) {
        assert.deepEqual(sent.options, { triggerTurn: true });
        return sent.message;
      }
      await new Promise((done) => setTimeout(done, 20));
    }
    return undefined;
  }

  async quit(): Promise<void> {
    await this.emit("session_shutdown", { reason: "quit" });
  }
}

/** The tools a session lists while it attends no team with work rules. */
const BASE = ["attend", "found", "retry", "send", "start", "team"];
/** The work tools. */
const WORK = [
  "abandon",
  "answer",
  "ask",
  "assignments",
  "create_assignment",
  "decide",
  "dispatch",
  "hand_back",
  "reclaim",
  "verify",
];

let dir = "";
let state = "";
let agentDir = "";
let peer = "";
let mails = 0;

function descant(...args: string[]): string {
  return execFileSync(bin!, args, {
    cwd: dir,
    env: { ...process.env, DESCANT_STATE_DIR: state },
    encoding: "utf8",
  });
}

/** The stand-in pi session, its extension loaded through the loader setup wrote. */
async function session(cwd?: string): Promise<StandIn> {
  const pi = new StandIn(cwd);
  const loader = join(agentDir, "extensions", "descant.js");
  const { default: load } = (await import(`${pathToFileURL(loader).href}?${pi.id}`)) as {
    default: (pi: unknown) => Promise<void>;
  };
  await load(pi.api);
  await pi.emit("session_start", { reason: "startup" });
  return pi;
}

/** A session attending the team, with the wake its pending mail gives it taken. */
async function attending(): Promise<StandIn> {
  const pi = await session();
  const attended = await pi.tool("attend", { team: "lead-peer" });
  assert.equal(attended["attends"], "lead-peer", JSON.stringify(attended));
  return pi;
}

/** `body` from the worker to the Human. */
async function mail(body: string): Promise<void> {
  const credential = readFileSync(join(state, "workers", `${peer}.credential`), "utf8").trim();
  mails += 1;
  await callAs(state, "send", { to: "lead", client_id: `m${mails}`, body }, {
    caller: () => ({ credential }),
  });
}

before(() => {
  if (!bin) return;
  dir = mkdtempSync(join(tmpdir(), "descant-pi-attended-"));
  chmodSync(dir, 0o700);
  state = join(dir, "state");
  agentDir = join(dir, "pi-agent");
  mkdirSync(agentDir);
  const stand = join(dir, "bin");
  mkdirSync(stand);
  // The worker's agent: gives a version when asked, and otherwise reads its input.
  writeFileSync(
    join(stand, "claude"),
    "#!/bin/sh\n[ \"$1\" = --version ] && exec echo '2.1.337 (Claude Code)'\ncat >/dev/null\n",
  );
  chmodSync(join(stand, "claude"), 0o755);
  // Every `descant` this test runs, `pi-found` and the daemon it starts included, finds the
  // stand-in first, and a configuration of its own.
  process.env["PATH"] = `${stand}:${process.env["PATH"]}`;
  process.env["DESCANT_CONFIG_DIR"] = stand;
  process.env["HOME"] = join(dir, "home");
  mkdirSync(join(dir, "home"));
  delete process.env["DESCANT_STATE_DIR"];
  delete process.env["DESCANT_CREDENTIAL_FILE"];
  // Setup with only pi to set up: no `claude` or `codex` on its `PATH`, no homes of theirs.
  execFileSync(bin, ["setup", "--yes"], {
    cwd: dir,
    env: {
      ...process.env,
      DESCANT_STATE_DIR: state,
      PI_CODING_AGENT_DIR: agentDir,
      PATH: "/usr/bin:/bin",
      CLAUDE_CONFIG_DIR: "",
      CODEX_HOME: "",
    },
    encoding: "utf8",
  });
});

after(() => {
  if (!bin) return;
  spawnSync(bin, ["daemon", "stop"], { env: { ...process.env, DESCANT_STATE_DIR: state } });
  rmSync(dir, { recursive: true, force: true });
});

// The first test runs before any daemon: setup alone gave the session its tools.
test("with no daemon ever started, the session has the attended tools and `found` founds a team", { skip }, async () => {
  const pi = await session();
  // The attended set, written here.
  assert.deepEqual(
    [...pi.tools.keys()].sort(),
    [
      "abandon",
      "answer",
      "ask",
      "assignments",
      "attend",
      "create_assignment",
      "decide",
      "dispatch",
      "found",
      "hand_back",
      "reclaim",
      "retry",
      "send",
      "start",
      "team",
      "verify",
    ],
  );
  // Attending nothing, it lists no work tool (AC-001).
  assert.deepEqual(pi.listed(), BASE);
  const team = await pi.tool("team", {});
  assert.equal(team["refusal"], "daemon_unreachable", JSON.stringify(team));
  const found = await pi.tool("found", { score: "lead-peer" });
  assert.equal(found["isError"], false, JSON.stringify(found));
  // The founder's card comes with the team (AC-020).
  assert.match(String(found["card"]), /You are participant \d+ in role `lead` of team `lead-peer`/);
  assert.match(String(found["card"]), /## Responsibility/);
  const described = await pi.tool("team", {});
  assert.equal(described["role"], "lead", JSON.stringify(described));
  assert.equal(described["card"], found["card"]);
  // A conversation-only team: still none.
  assert.deepEqual(pi.listed(), BASE);
  await pi.quit();
  peer = descant("start", "peer").split("\n")[0]!.replace(/^participant (\d+),.*$/, "$1");
});

test("a run completed acknowledges its batch; aborted, failed, cut off or with no stop gives it again", { skip }, async () => {
  const pi = await attending();
  await mail("one");
  const wake = await pi.wake();
  assert.ok(wake !== undefined && wake.customType === "descant-wake", "woken");
  assert.match(wake.content, /descant-wake:/);
  const batch = await pi.run({ wake });
  assert.match(batch ?? "", /one/);
  assert.equal(await pi.run(), undefined, "acknowledged: not given again");

  for (const how of [{ aborted: true }, { stop: "error" }, { stop: "length" }, { stop: null }]) {
    await mail(`two ${JSON.stringify(how)}`);
    const woken = await pi.wake();
    const first = await pi.run({ wake: woken, ...how });
    assert.match(first ?? "", /two/);
    // Unfinished: pending again, so the idle session is woken for it again.
    const again = await pi.wake();
    assert.match((await pi.run({ wake: again })) ?? "", /two/, JSON.stringify(how));
  }
  await pi.quit();
});

test("a session shut down in a run gives its batch again to the next one", { skip }, async () => {
  const pi = await attending();
  await mail("three");
  const wake = await pi.wake();
  assert.match((await pi.start(wake)) ?? "", /three/);
  await pi.quit();
  const next = await attending();
  const woken = await next.wake();
  assert.match((await next.run({ wake: woken })) ?? "", /three/);
  await next.quit();
});

test("a wake while pi is busy is given at its next settle; a person's run takes its place", { skip }, async () => {
  const pi = await attending();
  // pi is busy with something no run of the daemon's shows.
  pi.idle = false;
  await mail("four");
  assert.equal(await pi.wake(1_500), undefined, "not given while busy");
  pi.idle = true;
  await pi.emit("agent_settled", { aborted: false });
  const wake = await pi.wake();
  assert.match((await pi.run({ wake })) ?? "", /four/);

  // Held again, then the person starts a run: it takes the mail, and the wake is dropped.
  pi.idle = false;
  await mail("five");
  assert.equal(await pi.wake(1_500), undefined);
  assert.match((await pi.run()) ?? "", /five/);
  assert.equal(await pi.wake(1_500), undefined, "the held wake is not given");
  await pi.quit();
});

test("ten wakes without the person are the last; a person's run, with a wake held, starts the count again once", { skip }, async () => {
  const pi = await attending();
  const wakes = async (count: number) => {
    for (let i = 0; i < count; i += 1) {
      await mail(`wake ${i}`);
      const wake = await pi.wake();
      assert.ok(wake !== undefined, `wake ${i}`);
      assert.match((await pi.run({ wake })) ?? "", new RegExp(`wake ${i}`));
    }
  };
  await wakes(9);
  // The tenth wake is held: pi is busy with something no run of the daemon's shows.
  pi.idle = false;
  await mail("held");
  assert.equal(await pi.wake(1_500), undefined);
  // The person's run takes the mail and the held wake's place.
  assert.match((await pi.run()) ?? "", /held/);
  assert.equal(await pi.wake(1_500), undefined, "the held wake is not given");
  // The count started again, once: ten more wakes, and no eleventh.
  await wakes(10);
  await mail("the eleventh");
  assert.equal(await pi.wake(1_500), undefined, "no eleventh wake");
  assert.match((await pi.run()) ?? "", /the eleventh/);
  await pi.quit();
});

test("the daemon restarted during a run gives no wake before that run's end", { skip }, async () => {
  const pi = await attending();
  assert.equal(await pi.start(), undefined);
  descant("daemon", "stop");
  descant("daemon", "start");
  // The worker stopped with the daemon: started again, it can send.
  descant("start", "--again", peer);
  // The waiting call is made again meanwhile, while pi is busy.
  await new Promise((done) => setTimeout(done, 3_000));
  await mail("six");
  assert.equal(await pi.wake(3_000), undefined, "no wake while the run goes on");
  await pi.settle();
  const wake = await pi.wake();
  assert.match((await pi.run({ wake })) ?? "", /six/);
  await pi.quit();
});

test("a session with no key, or a wrong one, is refused", { skip }, async () => {
  const pi = await session();
  const key = join(state, "attended.key");
  const right = readFileSync(key, "utf8");
  // The extension and the daemon read the same file: a wrong key is one sent otherwise.
  const register = (sent: string) =>
    callAs(state, "session.register", {}, {
      caller: () => ({
        session: { key: sent, agent: "pi", session_id: pi.id, process: process.pid, directory: dir },
      }),
    });
  await assert.rejects(register(randomBytes(32).toString("hex")), (e: { toolError?: { refusal?: string } }) => {
    assert.equal(e.toolError?.refusal, "not_registered");
    return true;
  });
  await register(right);
  try {
    rmSync(key);
    const none = await pi.tool("team", {});
    assert.equal(none["refusal"], "not_registered", JSON.stringify(none));
    await assert.rejects(register(right), (e: { toolError?: { refusal?: string } }) => {
      assert.equal(e.toolError?.refusal, "not_registered");
      return true;
    });
  } finally {
    writeFileSync(key, right, { mode: 0o600 });
  }
  assert.equal((await pi.tool("team", {}))["isError"], false);
  await pi.quit();
});

test("an event the extension cannot read is reported, the session carries on, and `health` fails naming it", { skip }, async () => {
  const pi = await attending();
  await mail("seven");
  const wake = await pi.wake();
  assert.match((await pi.start(wake)) ?? "", /seven/);
  await pi.emit("message_end", { message: { role: "assistant", stopReason: "stop" } });
  // A settle with no boolean `aborted`: taken as unfinished, so the batch is given again.
  pi.idle = true;
  await pi.emit("agent_settled", { aborted: "no" });
  const again = await pi.wake();
  assert.match((await pi.run({ wake: again })) ?? "", /seven/);
  // A run's start of an unknown kind opens no turn.
  assert.equal(await pi.emit("before_agent_start", { messageType: "steer" }), undefined);
  await pi.quit();

  const health = spawnSync(bin!, ["health"], {
    cwd: dir,
    env: { ...process.env, DESCANT_STATE_DIR: state, PATH: "/usr/bin:/bin", CLAUDE_CONFIG_DIR: "", CODEX_HOME: "" },
    encoding: "utf8",
  });
  assert.notEqual(health.status, 0, health.stdout);
  const unread: [string, string][] = [
    ["agent_settled", "the event has no boolean `aborted`"],
    ["before_agent_start", "the event has no `messageType` of `user`, or of `custom` with a message"],
  ];
  for (const [event, why] of unread) {
    assert.match(
      health.stdout,
      new RegExp(
        `pi ${event} input: version [^,]+, broken: Descant's extension could not read the input of pi's ${event} event: ${why.replace(/[`()]/g, "\\$&")}`,
      ),
      health.stdout,
    );
  }
});

test("an attending session's card is in `attend` and is added to each run's system prompt", { skip }, async () => {
  const pi = await attending();
  const attended = await pi.tool("attend", { team: "lead-peer" });
  assert.match(String(attended["card"]), /in role `lead` of team `lead-peer`/);
  pi.idle = false;
  const result = (await pi.emit("before_agent_start", {
    messageType: "user",
    prompt: "go on",
    systemPrompt: "pi's own",
  })) as { systemPrompt?: string } | undefined;
  assert.equal(result?.systemPrompt, `pi's own\n\n${String(attended["card"])}`);
  await pi.settle();
  await pi.quit();
});

function git(cwd: string, ...args: string[]): string {
  return execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.invalid", ...args], {
    cwd,
    env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" },
    encoding: "utf8",
  }).trim();
}

// pi takes a changed tool list from its next run (FEAT-004/WP-014, AC-001 as written). Last:
// it stops the daemon.
test("the work tools are active only while the session attends a team with work rules", { skip }, async () => {
  const repo = join(dir, "repo");
  mkdirSync(repo);
  git(repo, "init", "--quiet", "--initial-branch=main");
  writeFileSync(join(repo, "a.txt"), "one\n");
  git(repo, "add", "a.txt");
  git(repo, "commit", "--quiet", "--message=base");
  const score = join(dir, "work.toml");
  writeFileSync(
    score,
    'descant_score = 1\nfounder = "lead"\n\n[roles.lead]\nmay_message = ["peer"]\nmay_start = ["peer"]\n' +
      'work = ["create", "dispatch", "answer", "decide"]\n\n[roles.peer]\nmay_message = ["lead"]\nwork = ["write"]\n',
  );
  const pi = await session(repo);
  assert.deepEqual(pi.listed(), BASE);
  const found = await pi.tool("found", { score, name: "work" });
  assert.equal(found["isError"], false, JSON.stringify(found));
  assert.deepEqual(pi.listed(), [...BASE, ...WORK].sort());
  // A run's start in the team keeps them.
  await pi.run();
  assert.deepEqual(pi.listed(), [...BASE, ...WORK].sort());
  const created = await pi.tool("create_assignment", { outcome: "Read the log.", base: "HEAD" });
  assert.equal(created["assignment"], 1, JSON.stringify(created));

  await pi.tool("attend", { team: "lead-peer" });
  assert.deepEqual(pi.listed(), BASE);
  await pi.run();
  assert.deepEqual(pi.listed(), BASE);

  await pi.tool("attend", { team: "work" });
  assert.deepEqual(pi.listed(), [...BASE, ...WORK].sort());
  // The daemon down: the tools stay, and a work tool says why (INV-009).
  descant("daemon", "stop");
  const unreachable = await pi.tool("assignments", {});
  assert.equal(unreachable["refusal"], "daemon_unreachable", JSON.stringify(unreachable));
  await pi.run();
  assert.deepEqual(pi.listed(), [...BASE, ...WORK].sort());
  await pi.quit();
});
