---
type: research
status: active
owner: Repository owner
summary: FEAT-004/Q-101 and Q-102 - Claude Code and pi commit in a git worktree, Codex's sandbox does not let it write any .git directory, so writers work in clones whose Git directory Descant keeps elsewhere, each worker started in its own and kept across dispatches.
---

# Spike — writers in working copies Descant makes

## Question

FEAT-004's design puts every writer in a `git worktree` Descant makes for its assignment, on a
branch Descant names ([brief](../features/FEAT-004-accountable-work/brief.md), decisions 4
and 5). Two things are unknown:

- **Q-101.** Does each coding agent, launched with the flags Descant gives a worker but allowed
  to write, edit files and run `git add` and `git commit` in such a working copy, whose Git
  metadata lives in the main repository's `.git`, with no trust or approval prompt, and inside
  its own sandbox where it has one?
- **Q-102.** A worker runs in the team's founding directory today. Can a running worker be moved
  into a working copy when an assignment is dispatched to it, keeping its agent session and
  conversation, or must it be started again there?

Which choice depends on it: the permission each agent needs for a writer role, and whether a
writer's process is started for its working copy or kept across dispatches.

## Timebox

Two hours of working time, one prompt per agent and variant.

## Pass conditions

1. Claude Code (`claude -p`, the worker's settings flags, `--permission-mode acceptEdits`,
   `--permission-prompts none`, only `git add`, `git commit` and `git log` allowed among shell
   commands) creates a file and commits it on the working copy's branch.
2. Codex (`workspace-write` sandbox, approval `never`) does the same, either with no writable
   root added, or with the main repository's `.git` added as a writable root.
3. pi (`--no-extensions` and the worker's other exclusions, tools `read,bash,edit,write`) does
   the same.
4. For each agent, the commit is on the working copy's branch, the working copy is clean after
   it, and the main repository's checkout and branch are unchanged.
5. For Q-102: for each agent, from its documented interface or the code Descant already runs,
   whether a running session can take a new working directory, and whether the alternative of
   keeping the worker's directory fixed and moving the working copy under it is possible.

## Reversal rule

- If an agent cannot commit in a working copy at any permission short of `allow`
  (`bypassPermissions`, `danger-full-access`), a writer role of that agent needs `allow`, the
  design says so, and setup's and `start`'s text say what that permits.
- If Codex commits only with the main `.git` as a writable root, the design gives that root, and
  says that a Codex writer can then write any repository metadata, other working copies' Git
  state included.
- If no agent can keep its conversation across a move, Q-102 goes back to the owner, as the
  brief requires.

## Result

Run on 2026-12-12 with Claude Code 2.1.341 (`haiku`), Codex 0.163.0 (`gpt-5.6-luna`) and pi
1.9.0 (`openai-codex/gpt-5.6-luna:low`), in a repository under `/tmp` with one `git worktree`
per agent on its own branch.

1. **Met.** Claude Code wrote `hello.txt`, ran `git add` and `git commit`, and reported the
   commit; the commit was on the working copy's branch, the copy clean, `main` unchanged. No
   prompt was shown or refused.
2. **Not met for a `git worktree`; met for a clone whose Git directory is not named `.git`.**
   In the worktree, Codex wrote `hello.txt`, then `git add` failed: `fatal: Unable to create
   '…/repo/.git/worktrees/w-codex/index.lock': Read-only file system`. The same with the main
   repository's `.git` given as a writable root
   (`sandbox_workspace_write.writable_roots`): Codex's `workspace-write` sandbox keeps every
   `.git` directory read-only, a writable root's included. In a clone made with
   `git clone --separate-git-dir <dir>`, whose `.git` is a file naming `<dir>`, with `<dir>` as
   the writable root, Codex added, committed (`db4da52 hello`) and left the copy clean.
3. **Met.** pi did the same with no prompt; pi has no sandbox.
4. Met for Claude Code and pi in their worktrees, and for Codex in its clone; the main
   repository's checkout stayed on `main` at the base, clean.
5. From the code Descant runs and the agents' interfaces:
   - Claude Code: a worker is `claude -p` with stream-json input and no session persistence;
     its working directory is its process's, and there is no input that changes it. Started
     again elsewhere, it starts a new conversation.
   - pi: `pi --mode rpc --no-session`; likewise no command changes the working directory.
   - Codex: the app-server's `turn/start` takes `cwd` and `sandboxPolicy`, "for this turn and
     subsequent turns" (its generated schema, `TurnStartParams`), so a running thread can move.
   - For every agent, the worker's directory can stay fixed while what is in it changes: if a
     worker of a writing role is started in a working copy of its own, dispatch can move that
     copy (still clean) to the assignment's base and branch with Git, and the process and its
     conversation stay.

Checked with Git alone, no agent: a clone made with `git clone --shared --separate-git-dir`
borrows the repository's objects through `objects/info/alternates`; a commit made in it on its
own branch, fetched by its id into the repository as `refs/descant/t/1/1`, is there with the
changed path Git's own `diff --name-only` gives, and the repository's checkout stays on `main`,
clean.

Run again with the clone D-011 names, after the design's first review asked for it: `git
clone --shared --no-checkout --separate-git-dir <dir>`, the base checked out on a new branch
through the alternates with no fetch, `<dir>` as Codex's one writable root. Codex added,
committed (`8d53e84 hello`) and left the copy clean.

Not observed: macOS, where Codex's sandbox is a different mechanism; the design's tests run
there before the feature closes.

**Answer.** Q-101: Claude Code (with `acceptEdits` and `git` commands allowed) and pi commit in
a `git worktree` with no prompt; Codex, in its `workspace-write` sandbox, can commit only where
the Git directory is not a `.git` directory and is a writable root, which a `git worktree` never
gives. Q-102: no agent's worker needs to move: a worker of a writing role can be started in a
working copy of its own, which dispatch puts at the assignment's base and branch while it is
clean, so its process and conversation stay; Codex could also move by `turn/start`'s `cwd`, the
others cannot. Q-102 does not go back to the owner.

## What follows

- **Proposed as D-011:** a writer's working copy is a clone of the team's repository made with
  `git clone --shared --separate-git-dir`, its Git directory in Descant's state directory, one
  per worker of a writing role, which starts in it; each candidate is fetched into the team's
  repository under `refs/descant/`. Chosen over `git worktree`, which Codex's sandbox cannot
  commit in, and over giving Codex writers `danger-full-access`. `--shared` borrows the team
  repository's objects, so making a copy costs no object copying.
- The design gives each agent's writer the narrowest permission that commits: Claude Code
  `acceptEdits` with `git` commands allowed, Codex `workspace-write` with the copy's Git
  directory as its writable root, pi as today. Each is a launch change in `agents`, covered by
  a real test per agent.
- FEAT-004's brief: Q-101 and Q-102 are answered here.
