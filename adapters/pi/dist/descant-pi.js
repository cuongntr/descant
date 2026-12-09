// Descant's extension for pi, built by adapters/pi/scripts/build.ts: do not edit.

// src/control.ts
import { lstatSync, readFileSync, realpathSync } from "node:fs";
import { createConnection } from "node:net";
import { dirname, join } from "node:path";

// src/generated/control.ts
var PROTOCOL_VERSION = 3;
var TOOLS = {
  "send": {
    "description": "Send a mail to a participant of your team in Descant, by participant id or by role name. Mail is how you answer a mail you were given: its `from` is the sender's participant id. The team's score decides whom you may message; a refusal says why, with a stable code.",
    "method": "send",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `send` tool.",
      "properties": {
        "body": {
          "description": "The mail's text.",
          "type": "string"
        },
        "client_id": {
          "description": "A new identifier of your own for this mail, such as a few random words. Give the same\none again only to retry this mail, which is then recorded once.",
          "type": "string"
        },
        "to": {
          "description": "The recipient: a participant id, such as the `from` of a mail you were given, or a role\nname that one participant holds.",
          "type": "string"
        }
      },
      "required": [
        "to",
        "body",
        "client_id"
      ],
      "type": "object"
    }
  },
  "start": {
    "description": "Start a new worker in your team in Descant for a role the team's score lets you start. Answers with its participant id, which you can send mail to.",
    "method": "start",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `start` tool.",
      "properties": {
        "role": {
          "description": "The role to start a new worker for.",
          "type": "string"
        }
      },
      "required": [
        "role"
      ],
      "type": "object"
    }
  },
  "team": {
    "description": "Your team in Descant: your participant id and role, the participants and roles you may send mail to, and the roles you may start a worker for.",
    "method": "team.describe",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `team` tool: none.",
      "type": "object"
    }
  }
};

// src/control.ts
var ANSWER_TIMEOUT_MS = 3e4;
var CallError = class extends Error {
  toolError;
  constructor(refusal, message) {
    super(message);
    this.toolError = refusal === null ? { message } : { refusal, message };
  }
};
function endpointFromEnv(env) {
  const stateDir = env["DESCANT_STATE_DIR"];
  const credentialFile = env["DESCANT_CREDENTIAL_FILE"];
  if (!stateDir || !credentialFile) {
    throw new Error("DESCANT_STATE_DIR and DESCANT_CREDENTIAL_FILE must be set by the daemon");
  }
  return { stateDir, credentialFile };
}
var me = process.geteuid?.() ?? -1;
function checkPrivate(stateDir) {
  const unsafe = (what) => new CallError(null, `refusing to talk to the daemon: ${what}`);
  let root;
  try {
    root = realpathSync(stateDir);
  } catch {
    throw unreachable(join(stateDir, "daemon.sock"), "no such file or directory");
  }
  for (let dir = dirname(root); ; dir = dirname(dir)) {
    const meta = lstatSync(dir);
    const sticky = (meta.mode & 512) !== 0;
    if (meta.uid !== 0 && meta.uid !== me || (meta.mode & 18) !== 0 && !sticky) {
      throw unsafe(`${dir} could be changed by another user (owner ${meta.uid}, mode ${(meta.mode & 4095).toString(8)})`);
    }
    if (dir === dirname(dir)) break;
  }
  const parts = [
    [root, "directory", (m) => m.isDirectory()],
    [join(root, "daemon.sock"), "socket", (m) => m.isSocket()]
  ];
  for (const [path, what, isKind] of parts) {
    let meta;
    try {
      meta = lstatSync(path);
    } catch {
      throw unreachable(path, "no such file or directory");
    }
    if (!isKind(meta) || meta.uid !== me || (meta.mode & 63) !== 0) {
      throw unsafe(
        `${path} is not a private ${what} of yours (owner ${meta.uid}, mode ${(meta.mode & 511).toString(8)}); if it is yours, run \`chmod go-rwx ${path}\``
      );
    }
  }
}
function unreachable(socket, why) {
  return new CallError(
    "daemon_unreachable",
    `no Descant daemon answers at ${socket} (${why}); start it with \`descant daemon start\``
  );
}
var Connection = class _Connection {
  buffered = Buffer.alloc(0);
  nextId = 1;
  waiting = null;
  lines = [];
  failed = null;
  socket;
  constructor(socket) {
    this.socket = socket;
    socket.on("data", (chunk) => {
      this.buffered = Buffer.concat([this.buffered, chunk]);
      for (let end = this.buffered.indexOf(10); end >= 0; end = this.buffered.indexOf(10)) {
        this.lines.push(this.buffered.subarray(0, end).toString("utf8"));
        this.buffered = this.buffered.subarray(end + 1);
      }
      this.wake();
    });
    const fail = (e) => {
      this.failed ??= e;
      this.wake();
    };
    socket.on("error", fail);
    socket.on("close", () => fail(new Error("the connection closed")));
  }
  static open(path) {
    return new Promise((done, failed) => {
      const socket = createConnection(path);
      socket.once("connect", () => done(new _Connection(socket)));
      socket.once("error", (e) => failed(unreachable(path, e.message)));
    });
  }
  wake() {
    const waiting = this.waiting;
    if (waiting === null) return;
    const line = this.lines.shift();
    if (line !== void 0) {
      this.waiting = null;
      waiting(line);
    } else if (this.failed !== null) {
      this.waiting = null;
      waiting(this.failed);
    }
  }
  nextLine() {
    return new Promise((done, failed) => {
      const timer = setTimeout(() => {
        this.waiting = null;
        failed(new Error(`no answer within ${ANSWER_TIMEOUT_MS / 1e3} s`));
      }, ANSWER_TIMEOUT_MS);
      this.waiting = (line) => {
        clearTimeout(timer);
        if (line instanceof Error) failed(line);
        else done(line);
      };
      this.wake();
    });
  }
  /** Calls `method` and gives its result; a refusal or a fault as a [`CallError`]. */
  async call(method, params) {
    const id = this.nextId++;
    this.socket.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}
`);
    const answer2 = JSON.parse(await this.nextLine());
    if (answer2.id !== id) {
      throw new CallError(null, `unreadable answer from the daemon: id ${String(answer2.id)}, not ${id}`);
    }
    if (answer2.error !== void 0) {
      const refusal = answer2.error.data?.refusal;
      if (refusal !== void 0) {
        throw new CallError(refusal, answer2.error.message);
      }
      throw new CallError(
        null,
        `the daemon could not serve this (${answer2.error.code}): ${answer2.error.message}`
      );
    }
    return answer2.result;
  }
  close() {
    this.socket.destroy();
  }
};
async function call(endpoint, method, args) {
  checkPrivate(endpoint.stateDir);
  const socket = join(endpoint.stateDir, "daemon.sock");
  const connection = await Connection.open(socket);
  try {
    let hello;
    try {
      hello = await connection.call("hello", {
        protocol: PROTOCOL_VERSION,
        client: "descant pi extension"
      });
    } catch (e) {
      if (e instanceof CallError) throw e;
      throw new CallError(
        "daemon_unreachable",
        `the Descant daemon did not answer (${e.message}); if it stopped, start it with \`descant daemon start\``
      );
    }
    if (hello.protocol !== PROTOCOL_VERSION) {
      throw new CallError(
        "version_mismatch",
        `the daemon speaks protocol ${hello.protocol} and this extension ${PROTOCOL_VERSION}; use the same Descant version for both (restart the daemon after an upgrade)`
      );
    }
    let credential;
    try {
      credential = readFileSync(endpoint.credentialFile, "utf8").trim();
    } catch (e) {
      throw new CallError(
        "not_registered",
        `cannot read the credential file ${endpoint.credentialFile}: ${e.message}`
      );
    }
    try {
      return await connection.call(method, { ...args, credential });
    } catch (e) {
      if (e instanceof CallError) throw e;
      throw new CallError(
        "daemon_unreachable",
        `the daemon did not answer (${e.message}): it may have stopped while serving this call. Once it runs again, a \`send\` given again with the same client_id is recorded at most once`
      );
    }
  } finally {
    connection.close();
  }
}

// src/extension.ts
var READ_ONLY_TOOLS = ["read", "grep", "find", "ls"];
var PERMISSION_TITLE = "descant: permission";
function answer(value, isError) {
  return {
    content: [{ type: "text", text: JSON.stringify(value) }],
    details: {},
    ...isError ? { isError: true } : {}
  };
}
function descant(pi) {
  const endpoint = endpointFromEnv(process.env);
  const refuse = process.env["DESCANT_PERMISSIONS"] !== "allow";
  for (const name of Object.keys(TOOLS)) {
    const tool = TOOLS[name];
    const takes = Object.keys("properties" in tool.parameters ? tool.parameters.properties : {});
    pi.registerTool({
      name,
      label: `Descant ${name}`,
      description: tool.description,
      // The schema's own JSON Schema, which pi validates arguments against.
      parameters: tool.parameters,
      async execute(_toolCallId, params) {
        const given = params ?? {};
        const extra = Object.keys(given).find((key) => !takes.includes(key));
        if (extra !== void 0) {
          return answer({ message: `the arguments of \`${name}\`: unknown field \`${extra}\`` }, true);
        }
        try {
          return answer(await call(endpoint, tool.method, given), false);
        } catch (e) {
          const error = e instanceof CallError ? e.toolError : { message: String(e) };
          return answer(error, true);
        }
      }
    });
  }
  if (refuse) {
    pi.on("tool_call", async (event, ctx) => {
      if (READ_ONLY_TOOLS.includes(event.toolName) || Object.hasOwn(TOOLS, event.toolName)) {
        return void 0;
      }
      const allowed = await ctx.ui.confirm(PERMISSION_TITLE, event.toolName);
      if (allowed) {
        return void 0;
      }
      return {
        block: true,
        reason: "Descant refused this: the role of this worker refuses permissions, so it may only read files and use Descant's tools"
      };
    });
  }
}
export {
  PERMISSION_TITLE,
  READ_ONLY_TOOLS,
  descant as default
};
