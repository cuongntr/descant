// Descant's extension for pi, built by adapters/pi/scripts/build.ts: do not edit.

// src/attended.ts
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { readFileSync as readFileSync2 } from "node:fs";
import { join as join2 } from "node:path";

// src/control.ts
import { lstatSync, readFileSync, realpathSync } from "node:fs";
import { createConnection } from "node:net";
import { dirname, join } from "node:path";

// src/generated/control.ts
var PROTOCOL_VERSION = 5;
var TOOLS = {
  "abandon": {
    "description": "Abandon a created or dispatched assignment in your team in Descant, with a reason: one you created, if your role has the work right `create`, or any, if it has `decide`. Its assignee and dispatcher get a notice; a handed-back one is abandoned with `decide`.",
    "method": "abandon",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `abandon` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the created or dispatched assignment.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "reason": {
          "description": "Why, in words; its assignee and dispatcher read it.",
          "type": "string"
        }
      },
      "required": [
        "assignment",
        "reason"
      ],
      "type": "object"
    }
  },
  "answer": {
    "description": "Answer a question on an assignment in your team in Descant, if your role has the work right `answer`: the assignee gets your answer as a notice in reply to the question's.",
    "method": "answer",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `answer` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the assignment the question is on, as its notice names it.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "text": {
          "description": "Your answer, in words.",
          "type": "string"
        }
      },
      "required": [
        "assignment",
        "text"
      ],
      "type": "object"
    }
  },
  "ask": {
    "description": "Ask a question about an assignment dispatched to you in Descant. Its dispatcher and the participants who may answer get it as a notice of kind `ask`; the answer comes to you as mail.",
    "method": "ask",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `ask` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the assignment dispatched to you.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "text": {
          "description": "Your question, in words.",
          "type": "string"
        }
      },
      "required": [
        "assignment",
        "text"
      ],
      "type": "object"
    }
  },
  "assignments": {
    "description": "The assignments of your team in Descant, newest first: each one's state, what it asks for, its base commit, creator, assignee and dispatcher. Name one to see its history: every event with who acted and when.",
    "method": "assignments",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `assignments` tool.",
      "properties": {
        "all": {
          "description": "With accepted and abandoned assignments too; by default only those not yet final.",
          "type": "boolean"
        },
        "assignment": {
          "description": "One assignment's id, to see it with its history; left out for the team's list.",
          "format": "uint64",
          "minimum": 0,
          "type": [
            "integer",
            "null"
          ]
        }
      },
      "type": "object"
    }
  },
  "create_assignment": {
    "description": "Create an assignment in your team in Descant, if your role has the work right `create`: what it asks for, and the commit of the team's repository it starts from. Answers with its id; `dispatch` gives it to a participant.",
    "method": "create_assignment",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `create_assignment` tool.",
      "properties": {
        "base": {
          "description": "The commit it starts from: any revision Git resolves in the team's repository, such as\n`HEAD`, a branch or a commit id.",
          "type": "string"
        },
        "outcome": {
          "description": "What the assignment asks for, in words, for whoever it is dispatched to.",
          "type": "string"
        },
        "scope": {
          "description": "For a writable assignment, the paths it may change, relative to the repository's top:\neach a file or a directory, `.` for all.",
          "items": {
            "type": "string"
          },
          "type": "array"
        },
        "writable": {
          "description": "Whether its assignee writes commits within `scope`; by default it is read-only, answered\nin words.",
          "type": "boolean"
        }
      },
      "required": [
        "outcome",
        "base"
      ],
      "type": "object"
    }
  },
  "decide": {
    "description": "Decide on a handed-back assignment in your team in Descant, if your role has the work right `decide`: `accept` it, naming a writable one's latest candidate, `send_back` with a reason to have it done again, or `abandon` it with a reason. Accepting records the decision only; it changes no branch. A candidate with contested paths, or without a passed verification your role requires, is accepted only with `override` and a reason. Its assignee and dispatcher get a notice.",
    "method": "decide",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `decide` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the handed-back assignment.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "candidate": {
          "description": "To accept a writable assignment: the number of its latest candidate, as its handback\nnotice names it.",
          "format": "uint32",
          "minimum": 0,
          "type": [
            "integer",
            "null"
          ]
        },
        "decision": {
          "description": "`accept` what was handed back, `send_back` to have it done again, or `abandon` it.",
          "oneOf": [
            {
              "const": "accept",
              "description": "Accept what was handed back. The assignment ends.",
              "type": "string"
            },
            {
              "const": "send_back",
              "description": "Return it to its assignee, with a reason, to be done again.",
              "type": "string"
            },
            {
              "const": "abandon",
              "description": "End it, with a reason.",
              "type": "string"
            }
          ]
        },
        "override": {
          "description": "Accept although the candidate changed paths another writer holds or another open\ncandidate changed, or has no passed verification your role requires; give the reason.",
          "type": "boolean"
        },
        "reason": {
          "anyOf": [
            {
              "description": "A mail's text on the wire.",
              "type": "string"
            },
            {
              "type": "null"
            }
          ],
          "description": "Why, in words: needed to send back or abandon, and with `override`; the assignee reads\nit."
        }
      },
      "required": [
        "assignment",
        "decision"
      ],
      "type": "object"
    }
  },
  "dispatch": {
    "description": "Dispatch a created assignment in your team in Descant to a participant, by participant id or by role name, if your role has the work right `dispatch`. The assignee is mailed a notice of kind `task`; it answers with `hand_back`. A writable one goes to a participant whose role may write, in its own copy of the repository, on the assignment's branch.",
    "method": "dispatch",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `dispatch` tool.",
      "properties": {
        "assignment": {
          "description": "The assignment's id, as `create_assignment` or `assignments` gave it.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "to": {
          "description": "The assignee: a participant id, or a role name that one participant holds.",
          "type": "string"
        }
      },
      "required": [
        "assignment",
        "to"
      ],
      "type": "object"
    }
  },
  "hand_back": {
    "description": "Hand back an assignment dispatched to you in Descant: a read-only one with what it asked for in words; a writable one once your work is committed on its branch in your copy, with nothing uncommitted left (commit first: a dirty copy is refused), naming the commit or leaving it to `HEAD`. Its dispatcher and the participants who may decide get a notice of kind `handback`, to accept it, send it back or abandon it.",
    "method": "hand_back",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `hand_back` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the assignment dispatched to you.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "commit": {
          "description": "For a writable assignment: the commit you hand back, which must be your copy's `HEAD`\non the assignment's branch; left out, `HEAD` is taken.",
          "type": [
            "string",
            "null"
          ]
        },
        "text": {
          "anyOf": [
            {
              "description": "A mail's text on the wire.",
              "type": "string"
            },
            {
              "type": "null"
            }
          ],
          "description": "For a read-only assignment: what it asked for, in words, your findings or your answer.\nA writable one takes none: say what you did in your commit's message."
        }
      },
      "required": [
        "assignment"
      ],
      "type": "object"
    }
  },
  "reclaim": {
    "description": "Reclaim a dispatched assignment in your team in Descant whose assignee is a worker that has stopped, if your role has the work right `dispatch`: its lease is taken back, the old holder's handback is then refused, and the assignment is created again, to be dispatched. A worker that runs, or is being started, is refused: stop it first. Its assignee and dispatcher get a notice.",
    "method": "reclaim",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `reclaim` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the dispatched assignment whose assignee has stopped.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        }
      },
      "required": [
        "assignment"
      ],
      "type": "object"
    }
  },
  "retry": {
    "description": "Retry a worker you started that Descant holds after two failed turns of its model provider, as Descant's alert about it says: its mail is offered to it again. Retry once the provider may answer again; after three retries without a completed turn only the Human may retry it.",
    "method": "retry",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `retry` tool.",
      "properties": {
        "participant": {
          "description": "The held worker's participant id, as Descant's alert about it names it.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        }
      },
      "required": [
        "participant"
      ],
      "type": "object"
    }
  },
  "send": {
    "description": "Send a mail to a participant of your team in Descant, by participant id or by role name. Mail is how you answer a mail you were given: its `from` is the sender's participant id; name its `mail` id in `reply_to`. The team's score decides whom you may message; a refusal says why, with a stable code.",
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
        "kind": {
          "anyOf": [
            {
              "description": "What a mail is (CHG-001, decision 3). In a team with work rules, `task`, `handback` and\n`rework` come only from the work tools; `alert` only from Descant.",
              "oneOf": [
                {
                  "const": "task",
                  "description": "Work given to the recipient.",
                  "type": "string"
                },
                {
                  "const": "handback",
                  "description": "Work handed back.",
                  "type": "string"
                },
                {
                  "const": "rework",
                  "description": "Work sent back to be done again.",
                  "type": "string"
                },
                {
                  "const": "ask",
                  "description": "A question.",
                  "type": "string"
                },
                {
                  "const": "note",
                  "description": "Anything else.",
                  "type": "string"
                },
                {
                  "const": "alert",
                  "description": "Descant's own report, such as a held worker's.",
                  "type": "string"
                }
              ]
            },
            {
              "type": "null"
            }
          ],
          "description": "What the mail is: `ask` for a question, `note` for anything else. In a team with work\nrules, `task`, `handback` and `rework` come only from the work tools; `alert` is\nDescant's own and always refused."
        },
        "reply_to": {
          "description": "The id of the mail this one answers: one you sent or were given in this team.",
          "format": "uint64",
          "minimum": 0,
          "type": [
            "integer",
            "null"
          ]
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
    "description": "Start a new worker in your team in Descant for a role the team's score lets you start. Answers with its participant id, which you can send mail to, and its isolation level, `none` or `worktree`: neither keeps it from writing anywhere your user can.",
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
  },
  "verify": {
    "description": "Have Descant run the verification of a handed-back assignment's latest candidate in your team, if your role has the work right `verify`: the command its repository names in `.descant/verification.toml` at the assignment's base, run in a copy of Descant's own at the candidate's commit. Runs go one at a time per team; you get the result as a notice naming the commit it ran on: `passed`, `failed`, `untrustworthy` or `undefined`.",
    "method": "verify",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `verify` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the handed-back assignment whose latest candidate is to be verified.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        }
      },
      "required": [
        "assignment"
      ],
      "type": "object"
    }
  }
};
var ATTENDED_TOOLS = {
  "abandon": {
    "description": "Abandon a created or dispatched assignment in your team in Descant, with a reason: one you created, if your role has the work right `create`, or any, if it has `decide`. Its assignee and dispatcher get a notice; a handed-back one is abandoned with `decide`.",
    "method": "abandon",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `abandon` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the created or dispatched assignment.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "reason": {
          "description": "Why, in words; its assignee and dispatcher read it.",
          "type": "string"
        }
      },
      "required": [
        "assignment",
        "reason"
      ],
      "type": "object"
    }
  },
  "answer": {
    "description": "Answer a question on an assignment in your team in Descant, if your role has the work right `answer`: the assignee gets your answer as a notice in reply to the question's.",
    "method": "answer",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `answer` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the assignment the question is on, as its notice names it.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "text": {
          "description": "Your answer, in words.",
          "type": "string"
        }
      },
      "required": [
        "assignment",
        "text"
      ],
      "type": "object"
    }
  },
  "ask": {
    "description": "Ask a question about an assignment dispatched to you in Descant. Its dispatcher and the participants who may answer get it as a notice of kind `ask`; the answer comes to you as mail.",
    "method": "ask",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `ask` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the assignment dispatched to you.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "text": {
          "description": "Your question, in words.",
          "type": "string"
        }
      },
      "required": [
        "assignment",
        "text"
      ],
      "type": "object"
    }
  },
  "assignments": {
    "description": "The assignments of your team in Descant, newest first: each one's state, what it asks for, its base commit, creator, assignee and dispatcher. Name one to see its history: every event with who acted and when.",
    "method": "assignments",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `assignments` tool.",
      "properties": {
        "all": {
          "description": "With accepted and abandoned assignments too; by default only those not yet final.",
          "type": "boolean"
        },
        "assignment": {
          "description": "One assignment's id, to see it with its history; left out for the team's list.",
          "format": "uint64",
          "minimum": 0,
          "type": [
            "integer",
            "null"
          ]
        }
      },
      "type": "object"
    }
  },
  "attend": {
    "description": "Attend one of the Human's open teams in Descant, which `team` lists: this session then acts there as the Human's participant, taking the team from another session attending it.",
    "method": "team.attend",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `attend` tool.",
      "properties": {
        "team": {
          "description": "One of the Human's open teams, by name, as `team` lists them.",
          "type": "string"
        }
      },
      "required": [
        "team"
      ],
      "type": "object"
    }
  },
  "create_assignment": {
    "description": "Create an assignment in your team in Descant, if your role has the work right `create`: what it asks for, and the commit of the team's repository it starts from. Answers with its id; `dispatch` gives it to a participant.",
    "method": "create_assignment",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `create_assignment` tool.",
      "properties": {
        "base": {
          "description": "The commit it starts from: any revision Git resolves in the team's repository, such as\n`HEAD`, a branch or a commit id.",
          "type": "string"
        },
        "outcome": {
          "description": "What the assignment asks for, in words, for whoever it is dispatched to.",
          "type": "string"
        },
        "scope": {
          "description": "For a writable assignment, the paths it may change, relative to the repository's top:\neach a file or a directory, `.` for all.",
          "items": {
            "type": "string"
          },
          "type": "array"
        },
        "writable": {
          "description": "Whether its assignee writes commits within `scope`; by default it is read-only, answered\nin words.",
          "type": "boolean"
        }
      },
      "required": [
        "outcome",
        "base"
      ],
      "type": "object"
    }
  },
  "decide": {
    "description": "Decide on a handed-back assignment in your team in Descant, if your role has the work right `decide`: `accept` it, naming a writable one's latest candidate, `send_back` with a reason to have it done again, or `abandon` it with a reason. Accepting records the decision only; it changes no branch. A candidate with contested paths, or without a passed verification your role requires, is accepted only with `override` and a reason. Its assignee and dispatcher get a notice.",
    "method": "decide",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `decide` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the handed-back assignment.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "candidate": {
          "description": "To accept a writable assignment: the number of its latest candidate, as its handback\nnotice names it.",
          "format": "uint32",
          "minimum": 0,
          "type": [
            "integer",
            "null"
          ]
        },
        "decision": {
          "description": "`accept` what was handed back, `send_back` to have it done again, or `abandon` it.",
          "oneOf": [
            {
              "const": "accept",
              "description": "Accept what was handed back. The assignment ends.",
              "type": "string"
            },
            {
              "const": "send_back",
              "description": "Return it to its assignee, with a reason, to be done again.",
              "type": "string"
            },
            {
              "const": "abandon",
              "description": "End it, with a reason.",
              "type": "string"
            }
          ]
        },
        "override": {
          "description": "Accept although the candidate changed paths another writer holds or another open\ncandidate changed, or has no passed verification your role requires; give the reason.",
          "type": "boolean"
        },
        "reason": {
          "anyOf": [
            {
              "description": "A mail's text on the wire.",
              "type": "string"
            },
            {
              "type": "null"
            }
          ],
          "description": "Why, in words: needed to send back or abandon, and with `override`; the assignee reads\nit."
        }
      },
      "required": [
        "assignment",
        "decision"
      ],
      "type": "object"
    }
  },
  "dispatch": {
    "description": "Dispatch a created assignment in your team in Descant to a participant, by participant id or by role name, if your role has the work right `dispatch`. The assignee is mailed a notice of kind `task`; it answers with `hand_back`. A writable one goes to a participant whose role may write, in its own copy of the repository, on the assignment's branch.",
    "method": "dispatch",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `dispatch` tool.",
      "properties": {
        "assignment": {
          "description": "The assignment's id, as `create_assignment` or `assignments` gave it.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "to": {
          "description": "The assignee: a participant id, or a role name that one participant holds.",
          "type": "string"
        }
      },
      "required": [
        "assignment",
        "to"
      ],
      "type": "object"
    }
  },
  "found": {
    "description": "Found a team in Descant from a score, a shipped score's name such as `lead-peer` or a score file's absolute path, in this session's working directory; this session then attends it, as the Human's participant. Starts Descant when it is not running.",
    "method": "team.found",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `found` tool.",
      "properties": {
        "name": {
          "description": "The team's name; by default the score's.",
          "type": [
            "string",
            "null"
          ]
        },
        "score": {
          "description": "A shipped score's name, such as `lead-peer`, or a score file's absolute path.",
          "type": "string"
        }
      },
      "required": [
        "score"
      ],
      "type": "object"
    }
  },
  "hand_back": {
    "description": "Hand back an assignment dispatched to you in Descant: a read-only one with what it asked for in words; a writable one once your work is committed on its branch in your copy, with nothing uncommitted left (commit first: a dirty copy is refused), naming the commit or leaving it to `HEAD`. Its dispatcher and the participants who may decide get a notice of kind `handback`, to accept it, send it back or abandon it.",
    "method": "hand_back",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `hand_back` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the assignment dispatched to you.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        },
        "commit": {
          "description": "For a writable assignment: the commit you hand back, which must be your copy's `HEAD`\non the assignment's branch; left out, `HEAD` is taken.",
          "type": [
            "string",
            "null"
          ]
        },
        "text": {
          "anyOf": [
            {
              "description": "A mail's text on the wire.",
              "type": "string"
            },
            {
              "type": "null"
            }
          ],
          "description": "For a read-only assignment: what it asked for, in words, your findings or your answer.\nA writable one takes none: say what you did in your commit's message."
        }
      },
      "required": [
        "assignment"
      ],
      "type": "object"
    }
  },
  "reclaim": {
    "description": "Reclaim a dispatched assignment in your team in Descant whose assignee is a worker that has stopped, if your role has the work right `dispatch`: its lease is taken back, the old holder's handback is then refused, and the assignment is created again, to be dispatched. A worker that runs, or is being started, is refused: stop it first. Its assignee and dispatcher get a notice.",
    "method": "reclaim",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `reclaim` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the dispatched assignment whose assignee has stopped.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        }
      },
      "required": [
        "assignment"
      ],
      "type": "object"
    }
  },
  "retry": {
    "description": "Retry a worker you started that Descant holds after two failed turns of its model provider, as Descant's alert about it says: its mail is offered to it again. Retry once the provider may answer again; after three retries without a completed turn only the Human may retry it.",
    "method": "retry",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `retry` tool.",
      "properties": {
        "participant": {
          "description": "The held worker's participant id, as Descant's alert about it names it.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        }
      },
      "required": [
        "participant"
      ],
      "type": "object"
    }
  },
  "send": {
    "description": "Send a mail to a participant of your team in Descant, by participant id or by role name. Mail is how you answer a mail you were given: its `from` is the sender's participant id; name its `mail` id in `reply_to`. The team's score decides whom you may message; a refusal says why, with a stable code.",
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
        "kind": {
          "anyOf": [
            {
              "description": "What a mail is (CHG-001, decision 3). In a team with work rules, `task`, `handback` and\n`rework` come only from the work tools; `alert` only from Descant.",
              "oneOf": [
                {
                  "const": "task",
                  "description": "Work given to the recipient.",
                  "type": "string"
                },
                {
                  "const": "handback",
                  "description": "Work handed back.",
                  "type": "string"
                },
                {
                  "const": "rework",
                  "description": "Work sent back to be done again.",
                  "type": "string"
                },
                {
                  "const": "ask",
                  "description": "A question.",
                  "type": "string"
                },
                {
                  "const": "note",
                  "description": "Anything else.",
                  "type": "string"
                },
                {
                  "const": "alert",
                  "description": "Descant's own report, such as a held worker's.",
                  "type": "string"
                }
              ]
            },
            {
              "type": "null"
            }
          ],
          "description": "What the mail is: `ask` for a question, `note` for anything else. In a team with work\nrules, `task`, `handback` and `rework` come only from the work tools; `alert` is\nDescant's own and always refused."
        },
        "reply_to": {
          "description": "The id of the mail this one answers: one you sent or were given in this team.",
          "format": "uint64",
          "minimum": 0,
          "type": [
            "integer",
            "null"
          ]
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
    "description": "Start a new worker in your team in Descant for a role the team's score lets you start. Answers with its participant id, which you can send mail to, and its isolation level, `none` or `worktree`: neither keeps it from writing anywhere your user can.",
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
  },
  "verify": {
    "description": "Have Descant run the verification of a handed-back assignment's latest candidate in your team, if your role has the work right `verify`: the command its repository names in `.descant/verification.toml` at the assignment's base, run in a copy of Descant's own at the candidate's commit. Runs go one at a time per team; you get the result as a notice naming the commit it ran on: `passed`, `failed`, `untrustworthy` or `undefined`.",
    "method": "verify",
    "parameters": {
      "additionalProperties": false,
      "description": "The params of the `verify` tool.",
      "properties": {
        "assignment": {
          "description": "The id of the handed-back assignment whose latest candidate is to be verified.",
          "format": "uint64",
          "minimum": 0,
          "type": "integer"
        }
      },
      "required": [
        "assignment"
      ],
      "type": "object"
    }
  }
};
var ATTENDED_BASE_TOOLS = ["team", "send", "start", "retry", "found", "attend"];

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
  /** Connects to `path`, within `withinMs` when given. */
  static open(path, withinMs) {
    return new Promise((done, failed) => {
      const socket = createConnection(path);
      const timer = withinMs === void 0 ? void 0 : setTimeout(() => {
        socket.destroy();
        failed(unreachable(path, `no connection within ${withinMs / 1e3} s`));
      }, withinMs);
      socket.once("connect", () => {
        clearTimeout(timer);
        done(new _Connection(socket));
      });
      socket.once("error", (e) => {
        clearTimeout(timer);
        failed(unreachable(path, e.message));
      });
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
  nextLine(withinMs) {
    return new Promise((done, failed) => {
      const timer = withinMs === null ? void 0 : setTimeout(() => {
        this.waiting = null;
        failed(new Error(`no answer within ${withinMs / 1e3} s`));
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
  async call(method, params, withinMs = ANSWER_TIMEOUT_MS) {
    const id = this.nextId++;
    this.socket.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}
`);
    const answer3 = JSON.parse(await this.nextLine(withinMs));
    if (answer3.id !== id) {
      throw new CallError(null, `unreadable answer from the daemon: id ${String(answer3.id)}, not ${id}`);
    }
    if (answer3.error !== void 0) {
      const refusal = answer3.error.data?.refusal;
      if (refusal !== void 0) {
        throw new CallError(refusal, answer3.error.message);
      }
      throw new CallError(
        null,
        `the daemon could not serve this (${answer3.error.code}): ${answer3.error.message}`
      );
    }
    return answer3.result;
  }
  close() {
    this.socket.destroy();
  }
};
async function call(endpoint, method, args) {
  return callAs(endpoint.stateDir, method, args, {
    caller: () => {
      try {
        return { credential: readFileSync(endpoint.credentialFile, "utf8").trim() };
      } catch (e) {
        throw new CallError(
          "not_registered",
          `cannot read the credential file ${endpoint.credentialFile}: ${e.message}`
        );
      }
    }
  });
}
async function callAs(stateDir, method, args, calling) {
  checkPrivate(stateDir);
  const socket = join(stateDir, "daemon.sock");
  const connection = await Connection.open(socket, calling.connectWithinMs);
  calling.opened?.(connection);
  const answerWithin = calling.answerWithinMs === void 0 ? ANSWER_TIMEOUT_MS : calling.answerWithinMs;
  try {
    let hello;
    try {
      hello = await connection.call(
        "hello",
        { protocol: PROTOCOL_VERSION, client: "descant pi extension" },
        answerWithin ?? ANSWER_TIMEOUT_MS
      );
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
    const caller = calling.caller();
    try {
      return await connection.call(method, { ...args, ...caller }, answerWithin);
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

// src/attended.ts
var BATCH_TYPE = "descant-batch";
var WAKE_TYPE = "descant-wake";
var CONNECT_WITHIN_MS = 1e3;
var ANSWER_WITHIN_MS = 1e3;
var RETRY_MS = 2e3;
var REOPEN_MS = 1e3;
var WORK_TOOLS = Object.keys(ATTENDED_TOOLS).filter(
  (name) => !ATTENDED_BASE_TOOLS.includes(name)
);
function answer(value, isError) {
  return {
    content: [{ type: "text", text: JSON.stringify(value) }],
    details: {},
    ...isError ? { isError: true } : {}
  };
}
function marksIn(text, kind) {
  return text.match(new RegExp(`${kind}:[A-Za-z0-9:_-]+`, "g")) ?? [];
}
function textOf(content) {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) {
    return content.map((part) => part && typeof part === "object" && "text" in part ? String(part.text) : "").join("\n");
  }
  return "";
}
function attended(pi, options) {
  let ctx = null;
  let run = null;
  let held = null;
  let waiter = null;
  let waiting = false;
  let stopped = false;
  let retry = null;
  const key = () => {
    try {
      return readFileSync2(join2(options.stateDir, "attended.key"), "utf8");
    } catch {
      throw new CallError(
        "not_registered",
        "Descant is not set up for this session: it has no registration key; `descant setup` sets it up"
      );
    }
  };
  const session = () => {
    const read = key();
    if (ctx === null) {
      throw new CallError("not_registered", "pi has not started this session yet");
    }
    return {
      key: read,
      agent: "pi",
      session_id: ctx.sessionManager.getSessionId(),
      process: process.pid,
      directory: ctx.cwd
    };
  };
  const calling = (more = {}) => ({
    caller: () => ({ session: session() }),
    connectWithinMs: CONNECT_WITHIN_MS,
    ...more
  });
  const quick = (method, args) => callAs(options.stateDir, method, args, calling({ answerWithinMs: ANSWER_WITHIN_MS }));
  const fault = (event, why) => {
    callAs(options.stateDir, "session.fault", { event, message: why }, {
      caller: () => ({
        session: { key: key(), agent: "pi", process: process.pid, directory: process.cwd() }
      }),
      connectWithinMs: CONNECT_WITHIN_MS,
      answerWithinMs: ANSWER_WITHIN_MS
    }).catch(() => void 0);
  };
  const later = (ms) => {
    if (stopped) return;
    retry = setTimeout(() => {
      retry = null;
      void wait();
    }, ms);
    retry.unref();
  };
  const give = (wake) => {
    if (ctx !== null && ctx.isIdle()) {
      held = null;
      pi.sendMessage({ customType: WAKE_TYPE, content: wake, display: true }, { triggerTurn: true });
    } else {
      held = wake;
    }
  };
  const wait = async () => {
    if (waiting || stopped || ctx === null) return;
    waiting = true;
    if (retry !== null) clearTimeout(retry);
    retry = null;
    const began = Date.now();
    let next = 0;
    try {
      const waited = await callAs(
        options.stateDir,
        "session.wait",
        { idle: ctx.isIdle() },
        calling({
          answerWithinMs: null,
          opened: (connection) => {
            waiter = connection;
          }
        })
      );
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
  let listed = false;
  const listWork = (work, always = false) => {
    if (work === listed && !always) return;
    listed = work;
    const others = pi.getActiveTools().filter((name) => !WORK_TOOLS.includes(name));
    pi.setActiveTools(work ? [...others, ...WORK_TOOLS] : others);
  };
  const refresh = async () => {
    try {
      const state = await quick("session.register", {});
      listWork(state.work === true);
    } catch {
    }
  };
  const stopWaiting = () => {
    stopped = true;
    if (retry !== null) clearTimeout(retry);
    retry = null;
    waiter?.close();
  };
  for (const name of Object.keys(ATTENDED_TOOLS)) {
    const tool = ATTENDED_TOOLS[name];
    const takes = Object.keys("properties" in tool.parameters ? tool.parameters.properties : {});
    pi.registerTool({
      name,
      label: `Descant ${name}`,
      description: tool.description,
      parameters: tool.parameters,
      // A work tool is made active while the session attends a team with work rules.
      ...WORK_TOOLS.includes(name) ? { defaultActive: false } : {},
      async execute(_toolCallId, params, _signal, _onUpdate, toolCtx) {
        ctx ??= toolCtx;
        const given = params ?? {};
        const extra = Object.keys(given).find((key2) => !takes.includes(key2));
        if (extra !== void 0) {
          return answer({ message: `the arguments of \`${name}\`: unknown field \`${extra}\`` }, true);
        }
        try {
          if (name === "found") {
            const result = await found(options, session(), given);
            void wait();
            return answer(result, false);
          }
          if (name === "team") {
            const state = await callAs(options.stateDir, "session.register", {}, calling());
            if (typeof state.attends !== "string") {
              return answer(state, false);
            }
          }
          return answer(await callAs(options.stateDir, tool.method, given, calling()), false);
        } catch (e) {
          const error = e instanceof CallError ? e.toolError : { message: String(e) };
          return answer(error, true);
        } finally {
          await refresh();
        }
      }
    });
  }
  pi.on("session_start", async (_event, startCtx) => {
    let id;
    try {
      id = startCtx.sessionManager.getSessionId();
    } catch {
      id = void 0;
    }
    if (typeof id !== "string" || id === "") {
      fault("session_start", "the context gave no session id (`ctx.sessionManager.getSessionId()`)");
      return;
    }
    ctx = startCtx;
    stopped = false;
    let work = false;
    try {
      work = (await quick("session.register", {})).work === true;
    } catch {
    }
    listWork(work, true);
    void wait();
  });
  pi.on("before_agent_start", async (event) => {
    held = null;
    const given = event;
    const custom = given.messageType === "custom";
    if (!(given.messageType === "user" || custom) || custom && (typeof given.message !== "object" || given.message === null || typeof given.message.customType !== "string")) {
      fault("before_agent_start", "the event has no `messageType` of `user`, or of `custom` with a message");
      run = null;
      return void 0;
    }
    const wakes = event.messageType === "custom" && event.message.customType === WAKE_TYPE ? marksIn(textOf(event.message.content), "descant-wake") : [];
    const turn = `pi-run-${randomUUID()}`;
    run = { turn, batchMark: null, lastStop: null };
    let started;
    try {
      started = await quick("session.turn_start", { agent_turn: turn, wakes });
    } catch {
      return void 0;
    }
    listWork(started.work === true);
    const systemPrompt = typeof started.card === "string" && started.card !== "" ? `${event.systemPrompt}

${started.card}` : void 0;
    if (typeof started.batch !== "string") {
      return systemPrompt === void 0 ? void 0 : { systemPrompt };
    }
    run.batchMark = marksIn(started.batch, "descant-batch").at(-1) ?? null;
    return {
      message: { customType: BATCH_TYPE, content: started.batch, display: true },
      ...systemPrompt === void 0 ? {} : { systemPrompt }
    };
  });
  pi.on("message_end", async (event) => {
    const message = event.message;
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
    const readable = typeof event.aborted === "boolean";
    if (!readable) {
      fault("agent_settled", "the event has no boolean `aborted`");
    }
    if (ended !== null) {
      const completed = readable && !event.aborted && ended.lastStop === "stop";
      try {
        await quick("session.turn_end", {
          agent_turn: ended.turn,
          outcome: completed ? "completed" : "interrupted",
          marks: completed && ended.batchMark !== null ? [ended.batchMark] : []
        });
      } catch {
      }
    }
    if (held !== null) {
      give(held);
    }
    void wait();
  });
  pi.on("session_shutdown", async (event) => {
    stopWaiting();
    if (typeof event.reason !== "string") {
      fault("session_shutdown", "the event has no `reason`");
      return;
    }
    if (event.reason !== "quit") return;
    try {
      await quick("session.end", {});
    } catch {
    }
  });
}
function found(options, caller, args) {
  return new Promise((done, failed) => {
    const child = spawn(options.descant, ["pi-found", "--state-dir", options.stateDir], {
      // Its failures are in its answer; pi's terminal is the person's.
      stdio: ["pipe", "pipe", "ignore"]
    });
    let out = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      out += chunk;
    });
    child.on(
      "error",
      (e) => failed(new CallError(null, `running ${options.descant}: ${e.message}`))
    );
    child.on("close", () => {
      let answered;
      try {
        answered = JSON.parse(out);
      } catch {
        failed(new CallError(null, `${options.descant} pi-found gave no answer`));
        return;
      }
      if (answered.error !== void 0) {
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
        arguments: args
      })
    );
  });
}

// src/extension.ts
var READ_ONLY_TOOLS = ["read", "grep", "find", "ls"];
var WRITER_TOOLS = ["edit", "write"];
var WRITER_GIT = ["add", "commit", "status", "diff", "log"];
var PLAIN = /^[A-Za-z0-9._\/:@%+,=-]$/;
var NEVER = /[$`\\!\u0000-\u001f\u007f]/;
var REFUSED_OPTIONS = [
  "-c",
  "-C",
  "--git-dir",
  "--work-tree",
  "--output",
  "--exec-path",
  "--namespace",
  "--config-env",
  "--super-prefix"
];
function words(command) {
  if (NEVER.test(command.replace(/\t/g, " "))) {
    return null;
  }
  const out = [];
  let word = null;
  let i = 0;
  while (i < command.length) {
    const c = command[i];
    if (c === " " || c === "	") {
      if (word !== null) out.push(word);
      word = null;
      i += 1;
    } else if (c === "'" || c === '"') {
      const end = command.indexOf(c, i + 1);
      if (end < 0) return null;
      word = (word ?? "") + command.slice(i + 1, end);
      i = end + 1;
    } else if (PLAIN.test(c)) {
      word = (word ?? "") + c;
      i += 1;
    } else {
      return null;
    }
  }
  if (word !== null) out.push(word);
  return out;
}
function plainGit(command) {
  if (typeof command !== "string") return false;
  const split = words(command);
  if (split === null || split.length < 2) return false;
  const [git, sub] = command.trim().split(/[ \t]+/);
  if (git !== "git" || split[0] !== "git" || sub !== split[1] || !WRITER_GIT.includes(sub)) {
    return false;
  }
  return split.slice(2).every(
    (arg) => !REFUSED_OPTIONS.some(
      (option) => arg === option || arg.startsWith(`${option}=`) || // A short option joined to its value, as `-C/x` or `-cname=value`.
      option.length === 2 && arg.startsWith(option)
    )
  );
}
var REFUSAL = "Descant refused this: the role of this worker refuses permissions, so it may only read files and use Descant's tools";
var WRITER_REFUSAL = "Descant refused this: the role of this worker refuses permissions. As a writer it may read files, edit and write files, use Descant's tools, and run one plain Git command at a time: `git add`, `git commit`, `git status`, `git diff` or `git log`, each as a command of its own, not joined to another with `&&` or `;`, and without `cd` or `git -C`";
var PERMISSION_TITLE = "descant: permission";
function answer2(value, isError) {
  return {
    content: [{ type: "text", text: JSON.stringify(value) }],
    details: {},
    ...isError ? { isError: true } : {}
  };
}
function descant(pi, options) {
  if (options !== void 0) {
    if (!process.env["DESCANT_CREDENTIAL_FILE"]) {
      attended(pi, options);
    }
    return;
  }
  const endpoint = endpointFromEnv(process.env);
  const refuse = process.env["DESCANT_PERMISSIONS"] !== "allow";
  const writer = process.env["DESCANT_WRITER"] === "1";
  const chosen = process.env["DESCANT_TOOLS"]?.split(",");
  for (const name of Object.keys(TOOLS)) {
    if (chosen !== void 0 && !chosen.includes(name)) {
      continue;
    }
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
          return answer2({ message: `the arguments of \`${name}\`: unknown field \`${extra}\`` }, true);
        }
        try {
          return answer2(await call(endpoint, tool.method, given), false);
        } catch (e) {
          const error = e instanceof CallError ? e.toolError : { message: String(e) };
          return answer2(error, true);
        }
      }
    });
  }
  if (refuse) {
    pi.on("tool_call", async (event, ctx) => {
      if (READ_ONLY_TOOLS.includes(event.toolName) || Object.hasOwn(TOOLS, event.toolName)) {
        return void 0;
      }
      if (writer && WRITER_TOOLS.includes(event.toolName)) {
        return void 0;
      }
      const input = event.input;
      if (writer && event.toolName === "bash" && plainGit(input?.command)) {
        return void 0;
      }
      const allowed = await ctx.ui.confirm(PERMISSION_TITLE, event.toolName);
      if (allowed) {
        return void 0;
      }
      return { block: true, reason: writer ? WRITER_REFUSAL : REFUSAL };
    });
  }
}
export {
  PERMISSION_TITLE,
  READ_ONLY_TOOLS,
  REFUSAL,
  WRITER_GIT,
  WRITER_REFUSAL,
  WRITER_TOOLS,
  descant as default,
  plainGit,
  words
};
