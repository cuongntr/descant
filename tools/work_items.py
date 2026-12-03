#!/usr/bin/env python3
"""Read the work packages of a plan and track them, whatever tracker the project uses.

The plan is the source of content and order. A tracker only holds status and evidence.

  work_items.py check  PLAN                 validate the work packages (exit 1 on errors)
  work_items.py export PLAN [--json]        the work items to create in a tracker
  work_items.py ready  PLAN [--status-json FILE]   packages whose dependencies are done
  work_items.py status PLAN [--status-json FILE]   every package with its status

Only for a project with no tracker (status kept in work-items.md beside the plan):

  work_items.py init   PLAN                 create or extend work-items.md; never resets a status
  work_items.py set    PLAN WP-003 done [--evidence "commit abc123; make test pass"]

FILE for --status-json maps package to status, e.g. {"WP-001": "done", "WP-002": "doing"},
built from whatever the tracker reports. Standard library only.
"""
import argparse
import json
import os
import re
import sys

STATUSES = ["todo", "doing", "review", "done", "blocked"]
RISKS = ["none", "schema", "data", "contract", "auth", "integration", "irreversible"]
REVIEW_RISKS = {"schema", "data", "contract", "auth", "irreversible"}
REQUIRED = ["outcome", "acceptance", "depends", "risk"]
HEAD_RX = re.compile(r"^#{2,4}\s+(WP-(\d+))\s*(?:[—–:-]\s*)?(.*?)\s*$")
FIELD_RX = re.compile(r"^\s*[-*]\s+\**([a-z]+)\**\s*:\s*(.*?)\s*$")


def fail(msg):
    print(f"error: {msg}", file=sys.stderr)
    sys.exit(2)


def repo_root(path):
    """The nearest ancestor of the plan that looks like a repository root; else the current directory."""
    d = os.path.dirname(os.path.abspath(path))
    while True:
        if any(os.path.exists(os.path.join(d, m)) for m in (".git", ".docs-conventions.json", "AGENTS.md")):
            return d
        up = os.path.dirname(d)
        if up == d:
            return os.getcwd()
        d = up


def id_width(root):
    try:
        with open(os.path.join(root, ".docs-conventions.json"), encoding="utf-8") as fh:
            return int(json.load(fh).get("id_width", 3))
    except (OSError, ValueError, AttributeError, TypeError):
        return 3


def read_plan(path):
    if not os.path.exists(path):
        fail(f"no such plan: {path}")
    with open(path, encoding="utf-8") as fh:
        lines = fh.read().split("\n")
    feature = None
    if lines and lines[0].strip() == "---":
        for l in lines[1:]:
            if l.strip() == "---":
                break
            m = re.match(r"^feature:\s*(FEAT-\d+)", l)
            if m:
                feature = m.group(1)
    if not feature:
        m = re.match(r"^(FEAT-\d+)-", os.path.basename(os.path.dirname(os.path.abspath(path))))
        feature = m.group(1) if m else None
    wps, cur, fenced = [], None, False
    for n, line in enumerate(lines, 1):
        if re.match(r"^\s*(```|~~~)", line):
            fenced = not fenced
            continue
        if fenced:
            continue
        h = HEAD_RX.match(line)
        if h:
            cur = {"id": h.group(1), "digits": h.group(2), "title": h.group(3), "line": n, "fields": {}}
            wps.append(cur)
            continue
        if re.match(r"^#{1,4}\s", line):
            cur = None
            continue
        if cur is not None:
            f = FIELD_RX.match(line)
            if f and f.group(1) in ("outcome", "acceptance", "reads", "depends", "risk"):
                cur["fields"].setdefault(f.group(1), f.group(2))
    return feature, wps


def split_list(value):
    return [v.strip() for v in re.split(r"[,;]", value or "") if v.strip()]


def deps_of(wp):
    raw = wp["fields"].get("depends", "")
    return [] if raw.strip().lower() in ("", "none", "-", "—") else re.findall(r"WP-\d+", raw)


def risks_of(wp):
    return [r.lower() for r in split_list(wp["fields"].get("risk", ""))]


def check(feature, wps, width=3):
    errs = []
    if not feature:
        errs.append("cannot tell which feature this plan belongs to: set 'feature: FEAT-NNN' in its frontmatter")
    if not wps:
        errs.append("no work packages found: each one starts with a heading like '### WP-001 — <title>'")
    ids = {}
    for wp in wps:
        where = f"{wp['id']} (line {wp['line']})"
        if len(wp["digits"]) != width:
            errs.append(f"{where}: use {width} digits")
        if wp["id"] in ids:
            errs.append(f"{where}: defined twice, first at line {ids[wp['id']]}")
        ids[wp["id"]] = wp["line"]
        if not wp["title"]:
            errs.append(f"{where}: the heading needs a title")
        for k in REQUIRED:
            if not wp["fields"].get(k):
                errs.append(f"{where}: field '{k}' is missing or empty")
        rs = risks_of(wp)
        bad = [r for r in rs if r not in RISKS]
        if bad:
            errs.append(f"{where}: unknown risk {bad}; use {', '.join(RISKS)}")
        if "none" in rs and len(rs) > 1:
            errs.append(f"{where}: risk 'none' cannot be combined with another risk")
        dep_raw = wp["fields"].get("depends", "")
        if dep_raw and dep_raw.strip().lower() not in ("none", "-", "—") and not deps_of(wp):
            errs.append(f"{where}: 'depends' must be WP ids or 'none'")
    for wp in wps:
        for d in deps_of(wp):
            if d not in ids:
                errs.append(f"{wp['id']}: depends on {d}, which this plan does not define")
            if d == wp["id"]:
                errs.append(f"{wp['id']}: depends on itself")
    graph = {wp["id"]: [d for d in deps_of(wp) if d in ids] for wp in wps}
    state = {}

    def visit(node, trail):
        if state.get(node) == 2:
            return
        if state.get(node) == 1:
            errs.append("dependency cycle: " + " -> ".join(trail[trail.index(node):] + [node]))
            return
        state[node] = 1
        for nxt in graph.get(node, []):
            visit(nxt, trail + [node])
        state[node] = 2

    for node in graph:
        visit(node, [])
    return errs


def item(feature, plan_rel, wp):
    rs = risks_of(wp) or ["none"]
    full = any(r != "none" for r in rs)
    review = any(r in REVIEW_RISKS for r in rs)
    f = wp["fields"]
    body = [f"Outcome: {f.get('outcome', '')}",
            f"Acceptance: {f.get('acceptance', '')}",
            f"Source: {plan_rel} § {wp['id']}"]
    if f.get("reads"):
        body.append(f"Reads: {f['reads']}")
    body.append(f"Verification: {'full' if full else 'scoped'}; independent check: {'required' if review else 'optional'}")
    return {
        "key": f"{feature}/{wp['id']}",
        "title": f"{feature}/{wp['id']} — {wp['title']}",
        "body": "\n".join(body),
        "depends": [f"{feature}/{d}" for d in deps_of(wp)],
        "labels": [f"feature:{feature}"] + [f"risk:{r}" for r in rs if r != "none"],
        "verification": "full" if full else "scoped",
        "independent_check": "required" if review else "optional",
    }


def state_path(plan):
    return os.path.join(os.path.dirname(os.path.abspath(plan)), "work-items.md")


def read_state(plan):
    """Return (header lines, {wp: [status, evidence]}) from work-items.md."""
    p = state_path(plan)
    rows, header = {}, []
    if os.path.exists(p):
        with open(p, encoding="utf-8") as fh:
            for line in fh.read().split("\n"):
                m = re.match(r"^\|\s*(WP-\d+)\s*\|\s*([a-z]*)\s*\|(.*)\|\s*$", line)
                if m:
                    rows[m.group(1)] = [m.group(2) or "todo", m.group(3).strip()]
                elif not rows and not re.match(r"^\|", line):
                    header.append(line)
    return header, rows


def write_state(plan, feature, wps, rows, header):
    if not any(l.strip() for l in header):
        header = ["---", "type: work-items", "status: active", "owner: <owner>",
                  "summary: Status of the work packages in plan.md, for a project without a tracker.",
                  f"feature: {feature}", "---", "",
                  "Changed only through `work_items.py set`. The plan holds content and order; this file holds status.", ""]
    while header and not header[-1].strip():
        header.pop()
    out = header + ["", "| WP | Status | Evidence |", "|---|---|---|"]
    for wp in wps:
        st, ev = rows.get(wp["id"], ["todo", ""])
        out.append(f"| {wp['id']} | {st} | {ev} |")
    for wid in rows:
        if wid not in {w["id"] for w in wps}:
            st, ev = rows[wid]
            out.append(f"| {wid} | {st} | {ev} |")
    with open(state_path(plan), "w", encoding="utf-8") as fh:
        fh.write("\n".join(out) + "\n")


def statuses(args, wps):
    if getattr(args, "status_json", None):
        try:
            with open(args.status_json, encoding="utf-8") as fh:
                raw = json.load(fh)
        except (OSError, ValueError) as exc:
            fail(f"cannot read {args.status_json}: {exc}")
        if not isinstance(raw, dict):
            fail(f"{args.status_json} must be a JSON object of key -> status")
        st = {k.split("/")[-1]: v for k, v in raw.items()}
        bad = sorted({v for v in st.values() if v not in STATUSES})
        if bad:
            fail(f"unknown status {bad} in {args.status_json}; use {', '.join(STATUSES)}")
        return {wp["id"]: st.get(wp["id"], "todo") for wp in wps}
    _, rows = read_state(args.plan)
    if not rows:
        fail("no status to read. With a tracker: pass --status-json FILE built from what the tracker reports. "
             "With no tracker: run 'init' once to create work-items.md beside the plan")
    return {wp["id"]: rows.get(wp["id"], ["todo"])[0] for wp in wps}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("check", "export", "ready", "status", "init", "set"):
        sp = sub.add_parser(name)
        sp.add_argument("plan")
        if name == "export":
            sp.add_argument("--json", action="store_true")
        if name in ("ready", "status"):
            sp.add_argument("--status-json")
        if name == "set":
            sp.add_argument("wp")
            sp.add_argument("status", choices=STATUSES)
            sp.add_argument("--evidence", default=None)
    args = ap.parse_args()
    feature, wps = read_plan(args.plan)
    root = repo_root(args.plan)
    errs = check(feature, wps, id_width(root))
    if args.cmd == "check":
        for e in errs:
            print(f"error: {e}")
        print(f"{len(wps)} work packages, {len(errs)} errors")
        sys.exit(1 if errs else 0)
    if errs:
        for e in errs:
            print(f"error: {e}", file=sys.stderr)
        fail("the plan does not pass 'check'; fix it first")
    plan_rel = os.path.relpath(os.path.abspath(args.plan), root).replace(os.sep, "/")

    if args.cmd == "export":
        items = [item(feature, plan_rel, wp) for wp in wps]
        if args.json:
            print(json.dumps(items, ensure_ascii=False, indent=2))
        else:
            for it in items:
                print(f"## {it['title']}\n{it['body']}")
                print(f"Depends: {', '.join(it['depends']) or 'none'}\nLabels: {', '.join(it['labels'])}\n")
        return

    if args.cmd == "init":
        header, rows = read_state(args.plan)
        added = [wp["id"] for wp in wps if wp["id"] not in rows]
        write_state(args.plan, feature, wps, rows, header)
        print(f"{state_path(args.plan)}: {len(wps)} packages, {len(added)} added")
        return

    if args.cmd == "set":
        header, rows = read_state(args.plan)
        if not rows:
            fail("no work-items.md yet; run 'init' first")
        evidence = None if args.evidence is None else re.sub(r"\s+", " ", args.evidence).replace("|", "/").strip()
        if args.wp not in {wp["id"] for wp in wps}:
            # A package an approved change removed from the plan can only be closed.
            if args.wp in rows and args.status == "done" and evidence:
                old = rows[args.wp][0]
                rows[args.wp] = ["done", evidence]
                write_state(args.plan, feature, wps, rows, header)
                print(f"{args.wp}: {old} -> done (no longer in the plan)")
                return
            fail(f"{args.wp} is not in the plan. If an approved change dropped it, close it with: "
                 f"set PLAN {args.wp} done --evidence \"dropped by CHG-NNN\"")
        st = {wp["id"]: rows.get(wp["id"], ["todo", ""])[0] for wp in wps}
        wp = next(w for w in wps if w["id"] == args.wp)
        if args.status in ("doing", "review", "done"):
            open_deps = [d for d in deps_of(wp) if st.get(d) != "done"]
            if open_deps:
                fail(f"{args.wp} depends on {', '.join(open_deps)}, not done yet")
        if args.status == "done" and not evidence:
            fail("closing a package needs --evidence (commit and what was verified)")
        cur = rows.get(args.wp, ["todo", ""])
        ev = cur[1] if evidence is None else evidence
        rows[args.wp] = [args.status, ev]
        write_state(args.plan, feature, wps, rows, header)
        print(f"{args.wp}: {cur[0]} -> {args.status}")
        return

    st = statuses(args, wps)
    if args.cmd == "ready":
        ready = [wp for wp in wps if st[wp["id"]] == "todo" and all(st.get(d) == "done" for d in deps_of(wp))]
        for wp in ready:
            print(f"{feature}/{wp['id']} — {wp['title']}  [risk: {wp['fields'].get('risk')}]")
        if not ready:
            left = [w["id"] for w in wps if st[w["id"]] != "done"]
            print("nothing ready" + (f"; not done: {', '.join(left)}" if left else "; every package is done"))
        return
    if args.cmd == "status":
        for wp in wps:
            print(f"{wp['id']}  {st[wp['id']]:8s} {wp['title']}")
        if not getattr(args, "status_json", None):
            known = {wp["id"] for wp in wps}
            for wid, (wst, _) in read_state(args.plan)[1].items():
                if wid not in known:
                    print(f"{wid}  {wst:8s} (no longer in the plan)")
        done = sum(1 for v in st.values() if v == "done")
        print(f"{done}/{len(wps)} done")


if __name__ == "__main__":
    main()
