// The extension against a real daemon (D-001, early check 4; the pi part of AC-005 and AC-006):
// it registers the tools the committed schema defines, calls the daemon with them over the
// control channel, and answers a refusal with the code the CLI gets. A refusing role asks before
// any tool that does more than read, and is blocked when the answer is no.
//
// The daemon is the `descant` binary named by DESCANT_BIN, which `cargo xtask verify` builds.

import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { plainGit, REFUSAL, WRITER_REFUSAL, words } from "../src/extension.ts";
import { TOOLS } from "../src/generated/control.ts";

const bin = process.env["DESCANT_BIN"];

/** A score whose founder may start `a` and message no one, and `a` may start `other`. */
const SCORE =
  'descant_score = 1\nfounder = "lead"\n[roles.lead]\nmay_start = ["a"]\n' +
  '[roles.a]\nmay_start = ["other"]\n[roles.other]\n';

interface Registered {
  name: string;
  description: string;
  parameters: unknown;
  execute: (id: string, params: unknown) => Promise<{ content: { text: string }[]; isError?: boolean }>;
}

type Handler = (event: { toolName: string }, ctx: unknown) => Promise<unknown>;

/** The extension loaded into a stand-in for pi's API, with `env` as the worker's environment. */
async function load(env: Record<string, string>) {
  const tools: Registered[] = [];
  const handlers = new Map<string, Handler>();
  const pi = {
    registerTool: (tool: Registered) => tools.push(tool),
    on: (event: string, handler: Handler) => handlers.set(event, handler),
  };
  const saved = { ...process.env };
  Object.assign(process.env, env);
  try {
    const { default: descant } = await import("../src/extension.ts");
    descant(pi as never);
  } finally {
    process.env = saved;
  }
  return { tools, handlers };
}

let dir = "";
let state = "";
let credentialFile = "";

function descant(...args: string[]): string {
  return execFileSync(bin!, args, {
    cwd: join(dir, "project"),
    env: { ...process.env, DESCANT_STATE_DIR: state },
    encoding: "utf8",
  });
}

before(() => {
  if (!bin) return;
  dir = mkdtempSync(join(tmpdir(), "descant-pi-"));
  chmodSync(dir, 0o700);
  state = join(dir, "state");
  mkdirSync(join(dir, "project"));
  writeFileSync(join(dir, "outside.toml"), SCORE);
  descant("team", "found", join(dir, "outside.toml"));
  credentialFile = join(state, "human.credential");
});

after(() => {
  if (!bin) return;
  spawnSync(bin, ["daemon", "stop"], { env: { ...process.env, DESCANT_STATE_DIR: state } });
  rmSync(dir, { recursive: true, force: true });
});

function parsed(result: { content: { text: string }[] }): Record<string, unknown> {
  return JSON.parse(result.content[0]!.text) as Record<string, unknown>;
}

test("the tools are the schema's, and each calls the daemon", { skip: !bin && "DESCANT_BIN is not set" }, async () => {
  const { tools } = await load({ DESCANT_STATE_DIR: state, DESCANT_CREDENTIAL_FILE: credentialFile });
  // Every tool a worker may be given, written here: the attended tools of the schema are not a
  // worker's. Without DESCANT_TOOLS, the extension registers them all.
  assert.deepEqual(
    tools.map((t) => t.name).sort(),
    [
      "abandon",
      "answer",
      "ask",
      "assignments",
      "create_assignment",
      "decide",
      "dispatch",
      "hand_back",
      "reclaim",
      "retry",
      "send",
      "start",
      "team",
      "verify",
    ],
  );
  assert.deepEqual(
    tools.map((t) => [t.name, t.description, t.parameters]),
    Object.entries(TOOLS).map(([name, t]) => [name, t.description, t.parameters]),
  );
  const team = tools.find((t) => t.name === "team")!;
  const described = await team.execute("1", {});
  assert.notEqual(described.isError, true, described.content[0]!.text);
  assert.equal(parsed(described)["role"], "lead");
});

test("a worker registers only the tools the daemon chose for its role", async () => {
  const env = { DESCANT_STATE_DIR: "/nowhere", DESCANT_CREDENTIAL_FILE: "/nowhere" };
  const peer = await load({ ...env, DESCANT_TOOLS: "team,send,start,retry,ask,hand_back,assignments" });
  assert.deepEqual(
    peer.tools.map((t) => t.name).sort(),
    ["ask", "assignments", "hand_back", "retry", "send", "start", "team"],
  );
  // A role without work rights: none of the work tools.
  const talk = await load({ ...env, DESCANT_TOOLS: "team,send,start,retry" });
  assert.deepEqual(
    talk.tools.map((t) => t.name).sort(),
    ["retry", "send", "start", "team"],
  );
});

test("a refused call answers the code the CLI gets", { skip: !bin && "DESCANT_BIN is not set" }, async () => {
  const { tools } = await load({ DESCANT_STATE_DIR: state, DESCANT_CREDENTIAL_FILE: credentialFile });
  const tool = (name: string) => tools.find((t) => t.name === name)!;
  const sent = await tool("send").execute("1", { to: "other", body: "x", client_id: "c1" });
  assert.equal(sent.isError, true);
  assert.equal(parsed(sent)["refusal"], "route_not_allowed");
  const started = await tool("start").execute("2", { role: "other" });
  assert.equal(started.isError, true);
  assert.equal(parsed(started)["refusal"], "start_not_allowed");
  // The CLI meets the same refusal with the same code.
  const cli = spawnSync(bin!, ["send", "--to", "other", "--client-id", "c2", "x"], {
    cwd: join(dir, "project"),
    env: { ...process.env, DESCANT_STATE_DIR: state },
    encoding: "utf8",
  });
  assert.notEqual(cli.status, 0);
  assert.match(cli.stderr + cli.stdout, /route_not_allowed/);
});

test("a parameter beyond those listed is refused before any call", { skip: !bin && "DESCANT_BIN is not set" }, async () => {
  // No daemon behind this state directory: a call made would be `daemon_unreachable`.
  const { tools } = await load({
    DESCANT_STATE_DIR: join(dir, "nowhere"),
    DESCANT_CREDENTIAL_FILE: credentialFile,
  });
  const started = await tools.find((t) => t.name === "start")!.execute("1", { role: "a", now: true });
  assert.equal(started.isError, true);
  assert.deepEqual(parsed(started), { message: "the arguments of `start`: unknown field `now`" });
});

test("no credential is `not_registered`, no daemon `daemon_unreachable`", { skip: !bin && "DESCANT_BIN is not set" }, async () => {
  const gone = await load({ DESCANT_STATE_DIR: state, DESCANT_CREDENTIAL_FILE: join(dir, "missing") });
  const unregistered = await gone.tools.find((t) => t.name === "team")!.execute("1", {});
  assert.equal(parsed(unregistered)["refusal"], "not_registered");
  const down = await load({ DESCANT_STATE_DIR: join(dir, "nowhere"), DESCANT_CREDENTIAL_FILE: credentialFile });
  const unreachable = await down.tools.find((t) => t.name === "team")!.execute("1", {});
  assert.equal(parsed(unreachable)["refusal"], "daemon_unreachable");
});

test("a refusing role asks before a tool that does more than read, and is blocked on no", async () => {
  const env = { DESCANT_STATE_DIR: "/nowhere", DESCANT_CREDENTIAL_FILE: "/nowhere" };
  const asked: [string, string][] = [];
  const ctx = (answer: boolean) => ({
    ui: {
      confirm: async (title: string, message: string) => {
        asked.push([title, message]);
        return answer;
      },
    },
  });
  for (const permissions of [{}, { DESCANT_PERMISSIONS: "refuse" }] as Record<string, string>[]) {
    const { handlers } = await load({ ...env, ...permissions });
    const toolCall = handlers.get("tool_call")!;
    for (const name of [
      "read", "grep", "find", "ls", "team", "send", "start", "retry", "create_assignment", "dispatch", "assignments",
    ]) {
      assert.equal(await toolCall({ toolName: name }, ctx(false)), undefined, name);
    }
    assert.equal(asked.length, 0);
    const refused = (await toolCall({ toolName: "bash" }, ctx(false))) as { block?: boolean };
    assert.equal(refused.block, true);
    assert.deepEqual(asked.pop(), ["descant: permission", "bash"]);
    assert.equal(await toolCall({ toolName: "write" }, ctx(true)), undefined);
    // A name an object has of its own is not one of Descant's tools.
    for (const name of ["constructor", "toString", "__proto__"]) {
      const blocked = (await toolCall({ toolName: name }, ctx(false))) as { block?: boolean };
      assert.equal(blocked.block, true, name);
    }
    asked.length = 0;
  }
  const { handlers } = await load({ ...env, DESCANT_PERMISSIONS: "allow" });
  assert.equal(handlers.has("tool_call"), false);
});

/** Git commands a writer refusing permissions runs without asking (FEAT-004/WP-013). */
const PLAIN_GIT = [
  "git add src/hello.txt",
  "git add .",
  "git add -A",
  "  git status  ",
  "git status --porcelain",
  "git diff",
  "git diff --cached --stat",
  "git log --oneline -3",
  'git commit -m "Add hello"',
  "git commit -m 'Add hello'",
  // Inside quotes a shell gives `;`, `|`, `&`, `<`, `>` and `#` no meaning: one message.
  'git commit -m "a;b"',
  'git commit -m "fix: a | b && c > d # e"',
  "git commit -m 'it''s'",
  'git commit -m "it\'s fine"',
  "git commit --author=writer -m x",
  "git\tcommit\t-m\tx",
];

/** Lookalikes refused: each is asked, and the daemon says no. */
const NOT_PLAIN_GIT = [
  "git add . && rm -rf x",
  "git add .; rm -rf x",
  "git add . || true",
  "git add . | cat",
  "git add . & sleep 1",
  "git log > /tmp/x",
  "git log >> x",
  "git commit -F - < msg",
  "git add `echo x`",
  "git add $(echo x)",
  'git commit -m "$(rm -rf x)"',
  'git commit -m "`id`"',
  'git commit -m "$HOME"',
  "git add ${x}",
  "git add .\nrm -rf x",
  "git add .\rrm -rf x",
  "git add .\\",
  "git -C /x commit -m x",
  "git -c core.hooksPath=/x commit -m x",
  "git --git-dir=/x commit -m x",
  "git --git-dir /x commit -m x",
  "git --work-tree=/x add .",
  "git -p log",
  "git commit -C HEAD",
  "git commit -C/x",
  "git commit -c HEAD",
  "git commit --git-dir=/x -m x",
  "git diff --output=/home/x/.bashrc",
  "git log --output /x",
  "GIT_DIR=x git commit -m x",
  "env git commit -m x",
  "command git add .",
  "sudo git add .",
  "/usr/bin/git add .",
  "'git' add .",
  '"git" add .',
  "git 'add' .",
  "git ad\"d\" .",
  "gitadd .",
  "git push",
  "git checkout main",
  "git reset --hard",
  "git rebase -i HEAD~2",
  "git config core.hooksPath /x",
  "git",
  "",
  "git add 'unterminated",
  'git commit -m "unterminated',
  "git add *",
  "git add src/?.txt",
  "git add [ab]",
  "git add ~/x",
  "git add {a,b}",
  "git add (x)",
  "git log # x",
  "git commit -m !!",
  "git add .\u0000",
  "(git add .)",
  "{ git add .; }",
];

test("a writer's plain Git commands are told apart from their lookalikes", () => {
  for (const command of PLAIN_GIT) {
    assert.equal(plainGit(command), true, command);
  }
  for (const command of NOT_PLAIN_GIT) {
    assert.equal(plainGit(command), false, command);
  }
  for (const command of [undefined, null, 1, ["git", "add"], { command: "git add ." }]) {
    assert.equal(plainGit(command), false, String(command));
  }
  assert.deepEqual(words('git commit -m "a;b"'), ["git", "commit", "-m", "a;b"]);
  assert.deepEqual(words("git commit -m 'it''s'"), ["git", "commit", "-m", "its"]);
});

test("a writer refusing permissions edits, writes and commits without asking, and is asked for the rest", async () => {
  const env = { DESCANT_STATE_DIR: "/nowhere", DESCANT_CREDENTIAL_FILE: "/nowhere" };
  const asked: string[] = [];
  const ctx = {
    ui: {
      confirm: async (_title: string, message: string) => {
        asked.push(message);
        return false;
      },
    },
  };
  type Call = (event: { toolName: string; input?: unknown }, ctx: unknown) => Promise<unknown>;
  const blocked = (answer: unknown) => (answer as { block?: boolean } | undefined)?.block === true;
  for (const permissions of [{}, { DESCANT_PERMISSIONS: "refuse" }] as Record<string, string>[]) {
    const { handlers } = await load({ ...env, ...permissions, DESCANT_WRITER: "1" });
    const toolCall = handlers.get("tool_call")! as Call;
    for (const name of ["edit", "write", "read", "ls", "hand_back"]) {
      assert.equal(await toolCall({ toolName: name, input: {} }, ctx), undefined, name);
    }
    for (const command of PLAIN_GIT) {
      assert.equal(await toolCall({ toolName: "bash", input: { command } }, ctx), undefined, command);
    }
    assert.deepEqual(asked, []);
    for (const command of NOT_PLAIN_GIT) {
      assert.ok(blocked(await toolCall({ toolName: "bash", input: { command } }, ctx)), command);
    }
    // The refusal tells a writer what goes through: one plain Git command at a time.
    const joined = await toolCall({ toolName: "bash", input: { command: "git add a && git commit -m a" } }, ctx);
    assert.deepEqual(joined, { block: true, reason: WRITER_REFUSAL });
    assert.ok(WRITER_REFUSAL.includes("each as a command of its own"));
    assert.ok(blocked(await toolCall({ toolName: "bash" }, ctx)));
    assert.ok(blocked(await toolCall({ toolName: "bash", input: {} }, ctx)));
    for (const name of ["powershell", "custom", "constructor"]) {
      assert.ok(blocked(await toolCall({ toolName: name, input: { command: "git add ." } }, ctx)), name);
    }
    assert.equal(asked.length, NOT_PLAIN_GIT.length + 6);
    assert.ok(asked.every((tool) => ["bash", "powershell", "custom", "constructor"].includes(tool)));
    asked.length = 0;
  }
  // Not a writer: `edit`, `write` and a plain Git command are asked, and refused, as before.
  for (const writer of [{}, { DESCANT_WRITER: "0" }, { DESCANT_WRITER: "true" }] as Record<string, string>[]) {
    const { handlers } = await load({ ...env, ...writer });
    const toolCall = handlers.get("tool_call")! as Call;
    for (const [name, input] of [
      ["edit", {}],
      ["write", {}],
      ["bash", { command: "git add ." }],
    ] as const) {
      assert.deepEqual(await toolCall({ toolName: name, input }, ctx), { block: true, reason: REFUSAL }, name);
    }
    assert.deepEqual(asked, ["edit", "write", "bash"]);
    asked.length = 0;
  }
});
