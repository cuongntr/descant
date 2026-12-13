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
