// The attended mode of Descant's extension (FEAT-003 design, "Attending", "Turns of an attended
// session", "Waking"): the extension loaded into the Human's own pi session by the loader setup
// writes, with no worker credential. It calls the daemon as that session, with the registration
// key and pi's session id, and serves the attended tools.
//
// - Each run's start (`before_agent_start`) is a turn's start, under a reference of the
//   extension's own; the batch the daemon opens is returned as a message pi adds to the run.
// - The run's end (`agent_settled`) is the turn's end: completed when not aborted and its last
//   stop was `stop`, unfinished otherwise.
// - A waiting call is kept open to the daemon, which answers it with a wake while the session is
//   idle with mail pending. The wake starts a run with `sendMessage(..., { triggerTurn: true })`,
//   or, if pi has become busy meanwhile, is kept and given at the next settle.
// - `session_shutdown` on quit ends the session. A session pi replaces in the same process
//   (`/new`, `/resume`, `/fork`) is not ended: the next one takes its place there.
//
// Every call reaches the daemon within a second or finds it absent; the session then goes on as
// an ordinary one. Only `found` starts the daemon, through the `descant` binary.
//
// pi takes a changed tool list from its next run (FEAT-004/WP-001), so the work tools are active
// only while the session attends a team with work rules (FEAT-004 design, decision 5): they are
// registered inactive, and made active or not from what the daemon says at the session's start,
// at each run's start and after each of Descant's tools.

import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { CallError, callAs, type Calling } from "./control.ts";
import type {
  SessionCaller,
  SessionState,
  ToolError,
  TurnStarted,
  Waited,
} from "./generated/control.ts";
import { ATTENDED_BASE_TOOLS, ATTENDED_TOOLS } from "./generated/control.ts";

/** What the loader gives the extension: the state directory and the `descant` binary. */
export interface AttendedOptions {
  stateDir: string;
  descant: string;
}

/** The custom message types of a batch and of a wake. */
export const BATCH_TYPE = "descant-batch";
export const WAKE_TYPE = "descant-wake";

/** How long a call of a turn's start or end may take in all (design, "When the daemon is down"). */
const CONNECT_WITHIN_MS = 1_000;
const ANSWER_WITHIN_MS = 1_000;
/** How long the waiting call waits before it is made again, while the daemon is absent. */
const RETRY_MS = 2_000;
/** The least time between two waiting calls answered without a wake. */
const REOPEN_MS = 1_000;

type ToolName = keyof typeof ATTENDED_TOOLS;

/** The work tools: listed only while the session attends a team with work rules. */
export const WORK_TOOLS: readonly string[] = Object.keys(ATTENDED_TOOLS).filter(
  (name) => !(ATTENDED_BASE_TOOLS as readonly string[]).includes(name),
);

/** A run of pi's, the turn the extension reports. */
interface Run {
  turn: string;
  batchMark: string | null;
  lastStop: string | null;
}

/** What a tool call answers: the method's result, or the tool error, as JSON text. */
function answer(value: unknown, isError: boolean) {
  return {
    content: [{ type: "text" as const, text: JSON.stringify(value) }],
    details: {},
    ...(isError ? { isError: true } : {}),
  };
}

/** The marks `kind:<…>` in `text`. */
function marksIn(text: string, kind: string): string[] {
  return text.match(new RegExp(`${kind}:[A-Za-z0-9:_-]+`, "g")) ?? [];
}

function textOf(content: unknown): string {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) {
    return content
      .map((part) => (part && typeof part === "object" && "text" in part ? String(part.text) : ""))
      .join("\n");
  }
  return "";
}

export function attended(pi: ExtensionAPI, options: AttendedOptions): void {
  let ctx: ExtensionContext | null = null;
  let run: Run | null = null;
  /** A wake the daemon gave while pi was busy, for the next settle. */
  let held: string | null = null;
  let waiter: { close(): void } | null = null;
  let waiting = false;
  let stopped = false;
  let retry: NodeJS.Timeout | null = null;

  /** The registration key, read now. */
  const key = (): string => {
    try {
      return readFileSync(join(options.stateDir, "attended.key"), "utf8");
    } catch {
      throw new CallError(
        "not_registered",
        "Descant is not set up for this session: it has no registration key; `descant setup` sets it up",
      );
    }
  };

  /** The session as pi names it, with the registration key read now. */
  const session = (): SessionCaller => {
    const read = key();
    if (ctx === null) {
      throw new CallError("not_registered", "pi has not started this session yet");
    }
    return {
      key: read,
      agent: "pi",
      session_id: ctx.sessionManager.getSessionId(),
      process: process.pid,
      directory: ctx.cwd,
    };
  };

  const calling = (more: Partial<Calling> = {}): Calling => ({
    caller: () => ({ session: session() }),
    connectWithinMs: CONNECT_WITHIN_MS,
    ...more,
  });

  /** A call of a turn's start or end: within a second to connect and a second to answer. */
  const quick = (method: string, args: object) =>
    callAs(options.stateDir, method, args, calling({ answerWithinMs: ANSWER_WITHIN_MS }));

  /**
   * Reports that pi gave `event` in a form the extension cannot read, `why`, for `health`
   * (design, RISK-003). Only the key names the caller: the session may be what was not read.
   * The session carries on; nothing is said when Descant is absent.
   */
  const fault = (event: string, why: string): void => {
    callAs(options.stateDir, "session.fault", { event, message: why }, {
      caller: () => ({
        session: { key: key(), agent: "pi", process: process.pid, directory: process.cwd() },
      }),
      connectWithinMs: CONNECT_WITHIN_MS,
      answerWithinMs: ANSWER_WITHIN_MS,
    }).catch(() => undefined);
  };

  const later = (ms: number) => {
    if (stopped) return;
    retry = setTimeout(() => {
      retry = null;
      void wait();
    }, ms);
    retry.unref();
  };

  /** Gives `wake`: a run now, or at the next settle if pi is busy. */
  const give = (wake: string) => {
    if (ctx !== null && ctx.isIdle()) {
      held = null;
      pi.sendMessage({ customType: WAKE_TYPE, content: wake, display: true }, { triggerTurn: true });
    } else {
      held = wake;
    }
  };

  /** Keeps one waiting call open while the session runs. */
  const wait = async (): Promise<void> => {
    if (waiting || stopped || ctx === null) return;
    waiting = true;
    if (retry !== null) clearTimeout(retry);
    retry = null;
    const began = Date.now();
    let next = 0;
    try {
      const waited = (await callAs(
        options.stateDir,
        "session.wait",
        { idle: ctx.isIdle() },
        calling({
          answerWithinMs: null,
          opened: (connection) => {
            waiter = connection;
          },
        }),
      )) as Waited;
      if (typeof waited.wake === "string" && !stopped) {
        give(waited.wake);
      } else if (Date.now() - began < REOPEN_MS) {
        next = REOPEN_MS;
      }
    } catch {
      next = RETRY_MS;
    } finally {
      waiter = null;
      waiting = false;
    }
    later(next);
  };

  /** Whether the work tools are active now. */
  let listed = false;

  /** Makes the work tools active while `work`, for pi's next run; the others stay as they are. */
  const listWork = (work: boolean, always = false) => {
    if (work === listed && !always) return;
    listed = work;
    const others = pi.getActiveTools().filter((name) => !WORK_TOOLS.includes(name));
    pi.setActiveTools(work ? [...others, ...WORK_TOOLS] : others);
  };

  /** Learns from the daemon whether the session attends a team with work rules; unchanged when
   * Descant is absent, so that a work tool then answers `daemon_unreachable` (INV-009). */
  const refresh = async (): Promise<void> => {
    try {
      const state = (await quick("session.register", {})) as SessionState;
      listWork(state.work === true);
    } catch {
      // Descant absent: the tools stay as they are.
    }
  };

  const stopWaiting = () => {
    stopped = true;
    if (retry !== null) clearTimeout(retry);
    retry = null;
    waiter?.close();
  };

  for (const name of Object.keys(ATTENDED_TOOLS) as ToolName[]) {
    const tool = ATTENDED_TOOLS[name];
    const takes = Object.keys("properties" in tool.parameters ? tool.parameters.properties : {});
    pi.registerTool({
      name,
      label: `Descant ${name}`,
      description: tool.description,
      parameters: tool.parameters as never,
      // A work tool is made active while the session attends a team with work rules.
      ...(WORK_TOOLS.includes(name) ? { defaultActive: false } : {}),
      async execute(_toolCallId, params, _signal, _onUpdate, toolCtx) {
        ctx ??= toolCtx;
        const given = (params ?? {}) as Record<string, unknown>;
        // A parameter beyond those listed is refused before any call, as `descant mcp` does.
        const extra = Object.keys(given).find((key) => !takes.includes(key));
        if (extra !== undefined) {
          return answer({ message: `the arguments of \`${name}\`: unknown field \`${extra}\`` }, true);
        }
        try {
          if (name === "found") {
            const result = await found(options, session(), given);
            void wait();
            return answer(result, false);
          }
          if (name === "team") {
            // A session attending nothing is told the Human's open teams, to attend one.
            const state = (await callAs(options.stateDir, "session.register", {}, calling())) as SessionState;
            if (typeof state.attends !== "string") {
              return answer(state, false);
            }
          }
          return answer(await callAs(options.stateDir, tool.method, given, calling()), false);
        } catch (e) {
          const error = e instanceof CallError ? e.toolError : { message: String(e) };
          return answer(error, true);
        } finally {
          // The call may have changed the team the session attends.
          await refresh();
        }
      },
    });
  }

  pi.on("session_start", async (_event, startCtx) => {
    let id: unknown;
    try {
      id = startCtx.sessionManager.getSessionId();
    } catch {
      id = undefined;
    }
    if (typeof id !== "string" || id === "") {
      fault("session_start", "the context gave no session id (`ctx.sessionManager.getSessionId()`)");
      return;
    }
    ctx = startCtx;
    stopped = false;
    let work = false;
    try {
      work = ((await quick("session.register", {})) as SessionState).work === true;
    } catch {
      // Descant absent: the session goes on as an ordinary one.
    }
    listWork(work, true);
    void wait();
  });

  pi.on("before_agent_start", async (event) => {
    // A run of the person's, or of a wake, takes the place of a wake kept for the next settle.
    held = null;
    const given = event as { messageType?: unknown; message?: { customType?: unknown } };
    const custom = given.messageType === "custom";
    if (
      !(given.messageType === "user" || custom) ||
      (custom && (typeof given.message !== "object" || given.message === null ||
        typeof given.message.customType !== "string"))
    ) {
      // Read as no turn: the run takes no mail, and a wake's run cannot pass for the person's.
      fault("before_agent_start", "the event has no `messageType` of `user`, or of `custom` with a message");
      run = null;
      return undefined;
    }
    const wakes =
      event.messageType === "custom" && event.message.customType === WAKE_TYPE
        ? marksIn(textOf(event.message.content), "descant-wake")
        : [];
    const turn = `pi-run-${randomUUID()}`;
    run = { turn, batchMark: null, lastStop: null };
    let started: TurnStarted;
    try {
      started = (await quick("session.turn_start", { agent_turn: turn, wakes })) as TurnStarted;
    } catch {
      return undefined;
    }
    listWork(started.work === true);
    // The Human's card in the team the session attends, added to this turn's system prompt
    // after pi's own (D-015).
    const systemPrompt =
      typeof started.card === "string" && started.card !== ""
        ? `${event.systemPrompt}\n\n${started.card}`
        : undefined;
    if (typeof started.batch !== "string") {
      return systemPrompt === undefined ? undefined : { systemPrompt };
    }
    run.batchMark = marksIn(started.batch, "descant-batch").at(-1) ?? null;
    return {
      message: { customType: BATCH_TYPE, content: started.batch, display: true },
      ...(systemPrompt === undefined ? {} : { systemPrompt }),
    };
  });

  pi.on("message_end", async (event) => {
    const message = event.message as { role?: string; stopReason?: string } | undefined;
    if (typeof message !== "object" || message === null) {
      fault("message_end", "the event has no `message`");
      return;
    }
    if (run !== null && message.role === "assistant") {
      run.lastStop = message.stopReason ?? null;
    }
  });

  pi.on("agent_settled", async (event) => {
    const ended = run;
    run = null;
    const readable = typeof (event as { aborted?: unknown }).aborted === "boolean";
    if (!readable) {
      fault("agent_settled", "the event has no boolean `aborted`");
    }
    if (ended !== null) {
      // Completed only after a last stop of `stop`: `error`, `length` (cut off at the token
      // limit) or no stop at all leave the batch unread or half read. A settle that cannot be
      // read is taken as unfinished, so the batch is given again.
      const completed = readable && !event.aborted && ended.lastStop === "stop";
      try {
        await quick("session.turn_end", {
          agent_turn: ended.turn,
          outcome: completed ? "completed" : "interrupted",
          marks: completed && ended.batchMark !== null ? [ended.batchMark] : [],
        });
      } catch {
        // Descant absent: the turn ends unfinished when the daemon next starts.
      }
    }
    if (held !== null) {
      give(held);
    }
    void wait();
  });

  pi.on("session_shutdown", async (event) => {
    stopWaiting();
    if (typeof (event as { reason?: unknown }).reason !== "string") {
      // Not ended: the daemon finds pi's process gone, or the next session takes its place.
      fault("session_shutdown", "the event has no `reason`");
      return;
    }
    if (event.reason !== "quit") return;
    try {
      await quick("session.end", {});
    } catch {
      // Descant absent: the daemon finds pi's process gone.
    }
  });
}

/** `found`, through `descant pi-found`, which reads the score and starts the daemon if needed. */
function found(
  options: AttendedOptions,
  caller: SessionCaller,
  args: Record<string, unknown>,
): Promise<unknown> {
  return new Promise((done, failed) => {
    const child = spawn(options.descant, ["pi-found", "--state-dir", options.stateDir], {
      // Its failures are in its answer; pi's terminal is the person's.
      stdio: ["pipe", "pipe", "ignore"],
    });
    let out = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk: string) => {
      out += chunk;
    });
    child.on("error", (e) =>
      failed(new CallError(null, `running ${options.descant}: ${e.message}`)),
    );
    child.on("close", () => {
      let answered: { result?: unknown; error?: ToolError };
      try {
        answered = JSON.parse(out) as typeof answered;
      } catch {
        failed(new CallError(null, `${options.descant} pi-found gave no answer`));
        return;
      }
      if (answered.error !== undefined) {
        const error = new CallError(answered.error.refusal ?? null, answered.error.message);
        failed(error);
      } else {
        done(answered.result);
      }
    });
    child.stdin.end(
      JSON.stringify({
        session_id: caller.session_id,
        process: caller.process,
        directory: caller.directory,
        arguments: args,
      }),
    );
  });
}
