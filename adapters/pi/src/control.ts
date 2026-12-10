// The control channel as Descant's pi extension speaks it (FEAT-002 design, "Agent tools"):
// for each call, connect to the daemon's socket, say `hello`, read the worker's credential file
// (or, in an attended session, the registration key), make one call, and close. Nothing is kept
// between calls, as `descant mcp` keeps nothing: a daemon that is down is `daemon_unreachable`
// whatever became of the file, and a stopped worker's call is `not_registered`.

import { lstatSync, readFileSync, realpathSync, type Stats } from "node:fs";
import { createConnection, type Socket } from "node:net";
import { dirname, join } from "node:path";
import type { HelloResult, Refusal, ToolError } from "./generated/control.ts";
import { PROTOCOL_VERSION } from "./generated/control.ts";

/** How long a call may wait for its answer, as the Rust client waits. */
const ANSWER_TIMEOUT_MS = 30_000;

/** What a refused or failed call is: the text of the tool's error. */
export class CallError extends Error {
  readonly toolError: ToolError;

  constructor(refusal: Refusal | null, message: string) {
    super(message);
    this.toolError = refusal === null ? { message } : { refusal, message };
  }
}

/** Where the worker reaches the daemon: its state directory and its credential file. */
export interface Endpoint {
  stateDir: string;
  credentialFile: string;
}

/** The endpoint the daemon gave the worker in its environment. */
export function endpointFromEnv(env: NodeJS.ProcessEnv): Endpoint {
  const stateDir = env["DESCANT_STATE_DIR"];
  const credentialFile = env["DESCANT_CREDENTIAL_FILE"];
  if (!stateDir || !credentialFile) {
    throw new Error("DESCANT_STATE_DIR and DESCANT_CREDENTIAL_FILE must be set by the daemon");
  }
  return { stateDir, credentialFile };
}

const me = process.geteuid?.() ?? -1;

/**
 * Refuses a state directory or socket another user could have put there: every directory
 * above it must be root's or this user's and writable by no one else unless sticky; the
 * directory and the socket must be this user's alone. The socket must exist.
 */
function checkPrivate(stateDir: string): void {
  const unsafe = (what: string) =>
    new CallError(null, `refusing to talk to the daemon: ${what}`);
  let root: string;
  try {
    root = realpathSync(stateDir);
  } catch {
    throw unreachable(join(stateDir, "daemon.sock"), "no such file or directory");
  }
  for (let dir = dirname(root); ; dir = dirname(dir)) {
    const meta = lstatSync(dir);
    const sticky = (meta.mode & 0o1000) !== 0;
    if ((meta.uid !== 0 && meta.uid !== me) || ((meta.mode & 0o022) !== 0 && !sticky)) {
      throw unsafe(`${dir} could be changed by another user (owner ${meta.uid}, mode ${(meta.mode & 0o7777).toString(8)})`);
    }
    if (dir === dirname(dir)) break;
  }
  const parts: [string, string, (m: Stats) => boolean][] = [
    [root, "directory", (m) => m.isDirectory()],
    [join(root, "daemon.sock"), "socket", (m) => m.isSocket()],
  ];
  for (const [path, what, isKind] of parts) {
    let meta: Stats;
    try {
      meta = lstatSync(path);
    } catch {
      throw unreachable(path, "no such file or directory");
    }
    if (!isKind(meta) || meta.uid !== me || (meta.mode & 0o077) !== 0) {
      throw unsafe(
        `${path} is not a private ${what} of yours (owner ${meta.uid}, mode ${(meta.mode & 0o777).toString(8)}); if it is yours, run \`chmod go-rwx ${path}\``,
      );
    }
  }
}

function unreachable(socket: string, why: string): CallError {
  return new CallError(
    "daemon_unreachable",
    `no Descant daemon answers at ${socket} (${why}); start it with \`descant daemon start\``,
  );
}

/** One connection: lines out, lines in, one request at a time. */
class Connection {
  private buffered = Buffer.alloc(0);
  private nextId = 1;
  private waiting: ((line: string | Error) => void) | null = null;
  private lines: string[] = [];
  private failed: Error | null = null;

  private readonly socket: Socket;

  constructor(socket: Socket) {
    this.socket = socket;
    socket.on("data", (chunk: Buffer) => {
      this.buffered = Buffer.concat([this.buffered, chunk]);
      // Split on LF only: a JSON string may hold U+2028, which a line reader would split on.
      for (let end = this.buffered.indexOf(0x0a); end >= 0; end = this.buffered.indexOf(0x0a)) {
        this.lines.push(this.buffered.subarray(0, end).toString("utf8"));
        this.buffered = this.buffered.subarray(end + 1);
      }
      this.wake();
    });
    const fail = (e: Error) => {
      this.failed ??= e;
      this.wake();
    };
    socket.on("error", fail);
    socket.on("close", () => fail(new Error("the connection closed")));
  }

  /** Connects to `path`, within `withinMs` when given. */
  static open(path: string, withinMs?: number): Promise<Connection> {
    return new Promise((done, failed) => {
      const socket = createConnection(path);
      const timer =
        withinMs === undefined
          ? undefined
          : setTimeout(() => {
              socket.destroy();
              failed(unreachable(path, `no connection within ${withinMs / 1000} s`));
            }, withinMs);
      socket.once("connect", () => {
        clearTimeout(timer);
        done(new Connection(socket));
      });
      socket.once("error", (e) => {
        clearTimeout(timer);
        failed(unreachable(path, e.message));
      });
    });
  }

  private wake(): void {
    const waiting = this.waiting;
    if (waiting === null) return;
    const line = this.lines.shift();
    if (line !== undefined) {
      this.waiting = null;
      waiting(line);
    } else if (this.failed !== null) {
      this.waiting = null;
      waiting(this.failed);
    }
  }

  private nextLine(withinMs: number | null): Promise<string> {
    return new Promise((done, failed) => {
      const timer =
        withinMs === null
          ? undefined
          : setTimeout(() => {
              this.waiting = null;
              failed(new Error(`no answer within ${withinMs / 1000} s`));
            }, withinMs);
      this.waiting = (line) => {
        clearTimeout(timer);
        if (line instanceof Error) failed(line);
        else done(line);
      };
      this.wake();
    });
  }

  /** Calls `method` and gives its result; a refusal or a fault as a [`CallError`]. */
  async call(method: string, params: object, withinMs: number | null = ANSWER_TIMEOUT_MS): Promise<unknown> {
    const id = this.nextId++;
    this.socket.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
    const answer = JSON.parse(await this.nextLine(withinMs)) as {
      id?: unknown;
      result?: unknown;
      error?: { code: number; message: string; data?: { refusal?: Refusal } };
    };
    if (answer.id !== id) {
      throw new CallError(null, `unreadable answer from the daemon: id ${String(answer.id)}, not ${id}`);
    }
    if (answer.error !== undefined) {
      const refusal = answer.error.data?.refusal;
      if (refusal !== undefined) {
        throw new CallError(refusal, answer.error.message);
      }
      throw new CallError(
        null,
        `the daemon could not serve this (${answer.error.code}): ${answer.error.message}`,
      );
    }
    return answer.result;
  }

  close(): void {
    this.socket.destroy();
  }
}

/** How a call is made: its time limits, and what names its caller. */
export interface Calling {
  /** The fields that name the caller, merged into the call's params: `{ credential }` or
   *  `{ session }`. Throws a [`CallError`] when they cannot be had. */
  caller: () => Record<string, unknown>;
  /** How long to wait to connect; unlimited when absent. */
  connectWithinMs?: number;
  /** How long to wait for each answer; `null` for no limit, as a waiting call has. */
  answerWithinMs?: number | null;
  /** Given the connection once it is open, so that the caller can close it. */
  opened?: (connection: { close(): void }) => void;
}

/**
 * Makes one call of the control channel as the worker: `method` with `args` and the worker's
 * credential. Gives the result; throws a [`CallError`] with the refusal's code when the daemon
 * refused, or with the message alone when the call failed otherwise.
 */
export async function call(endpoint: Endpoint, method: string, args: object): Promise<unknown> {
  return callAs(endpoint.stateDir, method, args, {
    caller: () => {
      try {
        return { credential: readFileSync(endpoint.credentialFile, "utf8").trim() };
      } catch (e) {
        throw new CallError(
          "not_registered",
          `cannot read the credential file ${endpoint.credentialFile}: ${(e as Error).message}`,
        );
      }
    },
  });
}

/** Makes one call of the control channel to the daemon of `stateDir`, as `calling` says. */
export async function callAs(
  stateDir: string,
  method: string,
  args: object,
  calling: Calling,
): Promise<unknown> {
  checkPrivate(stateDir);
  const socket = join(stateDir, "daemon.sock");
  const connection = await Connection.open(socket, calling.connectWithinMs);
  calling.opened?.(connection);
  const answerWithin = calling.answerWithinMs === undefined ? ANSWER_TIMEOUT_MS : calling.answerWithinMs;
  try {
    let hello: HelloResult;
    try {
      hello = (await connection.call(
        "hello",
        { protocol: PROTOCOL_VERSION, client: "descant pi extension" },
        answerWithin ?? ANSWER_TIMEOUT_MS,
      )) as HelloResult;
    } catch (e) {
      if (e instanceof CallError) throw e;
      // A daemon that took the connection but did not answer `hello` is not reached.
      throw new CallError(
        "daemon_unreachable",
        `the Descant daemon did not answer (${(e as Error).message}); if it stopped, start it with \`descant daemon start\``,
      );
    }
    if (hello.protocol !== PROTOCOL_VERSION) {
      throw new CallError(
        "version_mismatch",
        `the daemon speaks protocol ${hello.protocol} and this extension ${PROTOCOL_VERSION}; use the same Descant version for both (restart the daemon after an upgrade)`,
      );
    }
    const caller = calling.caller();
    try {
      return await connection.call(method, { ...args, ...caller }, answerWithin);
    } catch (e) {
      if (e instanceof CallError) throw e;
      // The request may have reached the daemon before it stopped answering.
      throw new CallError(
        "daemon_unreachable",
        `the daemon did not answer (${(e as Error).message}): it may have stopped while serving this call. Once it runs again, a \`send\` given again with the same client_id is recorded at most once`,
      );
    }
  } finally {
    connection.close();
  }
}
