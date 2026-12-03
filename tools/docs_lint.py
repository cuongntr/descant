#!/usr/bin/env python3
"""Check a repository's docs against references/conventions.md.

Usage:  python3 docs_lint.py [REPO_ROOT] [--json]

Exit status 1 when there is at least one error, 0 otherwise. Warnings never fail.
Standard library only, so it runs the same under any agent harness and in CI.
A project deviates by declaring it in REPO_ROOT/.docs-conventions.json.
"""
import argparse
import json
import os
import re
import sys

DEFAULTS = {
    "docs_root": "docs",
    "agents_md_max_bytes": 8192,
    "id_width": 3,
    "extra_prefixes": [],
    "ignore_prefixes": [],
    "extra_types": [],
    "ignore_paths": [],
    "allow_revision_history": False,
}
PREFIXES = ["FEAT", "G", "REQ", "AC", "Q", "D", "INV", "RISK", "WP", "CHG"]
PROJECT_SCOPED = {"FEAT", "G", "D", "INV"}
TYPES = ["product", "glossary", "architecture", "invariants", "decisions", "decision", "roadmap",
         "research", "brief", "prd", "design", "plan", "change", "work-items"]
STATUSES = ["draft", "active", "archived"]
REQUIRED_KEYS = ["type", "status", "owner", "summary"]
# Upper-case tokens followed by a number that are names of standards, not identifiers.
NOT_IDS = {"UTF", "ISO", "SHA", "RFC", "HTTP", "HTTPS", "TLS", "SSL", "CVE", "CWE", "GHSA", "UTC", "GMT",
           "AES", "RSA", "TCP", "UDP", "IEEE", "ECMA", "ASCII", "BLAKE", "MD", "PKCS", "FIPS", "NIST",
           "PEP", "JEP", "BIP", "EIP", "KEP", "ARM", "AMD", "X", "V", "ES", "HS", "RS", "PS", "ED", "EC",
           "IPV", "WCAG", "OWASP", "COVID", "GPT", "JDK", "SDK", "OS", "NFC", "USB", "CP", "GB", "ID"}

ID_RX = re.compile(r"(?<![A-Za-z0-9_])([A-Z]{1,6})-(\d+)(?!\d)")
DEF_RX = re.compile(r"^\s*(?:\|\s*|[-*+]\s+|#{1,6}\s+)?\*{0,2}`?([A-Z]{1,6})-(\d+)\b")
INLINE_AC_RX = re.compile(r"(?<![A-Za-z0-9_/])AC-(\d+)\s*[:—–]")
FEATURE_DIR_RX =re.compile(r"^FEAT-(\d+)-[a-z0-9][a-z0-9-]*$")
HISTORY_RX = re.compile(r"^#{1,6}\s*(?:\d+[.)]?\s*)?(revision history|change ?log|lịch sử sửa đổi|lịch sử thay đổi)\b", re.I)
STATE_HEADING_RX = re.compile(r"^#{1,6}\s*(current state|current status|project status|trạng thái|tình trạng)\b", re.I)


class Report:
    def __init__(self):
        self.items = []

    def add(self, level, path, line, code, msg):
        self.items.append({"level": level, "path": path, "line": line, "code": code, "message": msg})

    def error(self, path, line, code, msg):
        self.add("error", path, line, code, msg)

    def warn(self, path, line, code, msg):
        self.add("warning", path, line, code, msg)


def load_config(root):
    cfg = dict(DEFAULTS)
    p = os.path.join(root, ".docs-conventions.json")
    if os.path.exists(p):
        try:
            with open(p, encoding="utf-8") as fh:
                user = json.load(fh)
        except (OSError, ValueError) as exc:
            raise SystemExit(f".docs-conventions.json: cannot read: {exc}")
        if not isinstance(user, dict):
            raise SystemExit(".docs-conventions.json: must be a JSON object")
        unknown = sorted(set(user) - set(DEFAULTS))
        if unknown:
            raise SystemExit(f".docs-conventions.json: unknown keys {unknown}")
        cfg.update(user)
    return cfg


def split_frontmatter(lines):
    """Return (dict or None, index of first body line)."""
    if not lines or lines[0].strip() != "---":
        return None, 0
    fm = {}
    for i in range(1, len(lines)):
        if lines[i].strip() == "---":
            return fm, i + 1
        m = re.match(r"^([A-Za-z_][\w-]*):\s*(.*?)\s*(?:#.*)?$", lines[i])
        if m:
            fm[m.group(1)] = m.group(2).strip().strip("'\"")
    return None, 0  # never closed


def visible_lines(lines, start):
    """Yield (line_no, text) with fenced code, inline code and URLs blanked out."""
    fenced = False
    for i in range(start, len(lines)):
        raw = lines[i]
        if re.match(r"^\s*(```|~~~)", raw):
            fenced = not fenced
            continue
        if fenced:
            continue
        text = re.sub(r"`[^`]*`", " ", raw)
        text = re.sub(r"https?://\S+", " ", text)
        yield i + 1, text


def scope_of(prefix, rel, feature, in_product_docs):
    # Anything numbered in docs/product/ (requirements, questions) is project-wide.
    if prefix in PROJECT_SCOPED or in_product_docs:
        return "project"
    if feature:
        return "feature:" + feature
    return "file:" + rel


def lint(root):
    cfg = load_config(root)
    rep = Report()
    prefixes = set(PREFIXES) | set(cfg["extra_prefixes"])
    ignored = NOT_IDS | set(cfg["ignore_prefixes"])
    types = set(TYPES) | set(cfg["extra_types"])
    width = int(cfg["id_width"])
    docs = cfg["docs_root"].strip("/")

    agents = os.path.join(root, "AGENTS.md")
    if os.path.exists(agents):
        size = os.path.getsize(agents)
        if size > cfg["agents_md_max_bytes"]:
            rep.error("AGENTS.md", 1, "agents-size",
                      f"{size} bytes, over the {cfg['agents_md_max_bytes']} byte budget; every session loads this file. "
                      "Move command details, status and history to their homes and link to them")
        with open(agents, encoding="utf-8", errors="replace") as fh:
            for n, line in enumerate(fh, 1):
                if STATE_HEADING_RX.match(line):
                    rep.warn("AGENTS.md", n, "agents-state",
                             "project state in the always-loaded file goes stale; keep it in the tracker")

    files = []
    for dp, dn, fn in os.walk(os.path.join(root, docs)):
        dn.sort()
        for f in sorted(fn):
            if f.endswith(".md"):
                rel = os.path.relpath(os.path.join(dp, f), root).replace(os.sep, "/")
                if not any(rel == ip or rel.startswith(ip.rstrip("/") + "/") for ip in cfg["ignore_paths"]):
                    files.append(rel)

    defs = {}      # (scope, id) -> (path, line)
    refs = []      # (path, line, prefix, id, feature, qualified_feature)
    decision_files = []
    for rel in files:
        with open(os.path.join(root, rel), encoding="utf-8", errors="replace") as fh:
            lines = fh.read().split("\n")
        parts = rel.split("/")
        feature = None
        if len(parts) > 2 and parts[0] == docs and parts[1] == "features":
            m = FEATURE_DIR_RX.match(parts[2])
            if m and len(m.group(1)) == width:
                feature = "FEAT-" + m.group(1)
                defs.setdefault(("project", feature), (rel, 1))
            elif len(parts) > 3:
                rep.error(rel, 1, "feature-folder",
                          f"feature folder '{parts[2]}' must be FEAT-{'N' * width}-<slug> in lower-case kebab")

        fm, body = split_frontmatter(lines)
        if fm is None:
            rep.error(rel, 1, "frontmatter", "missing or unclosed YAML frontmatter (type, status, owner, summary)")
            fm = {}
        else:
            for k in REQUIRED_KEYS:
                if not fm.get(k):
                    rep.error(rel, 1, "frontmatter", f"frontmatter key '{k}' is missing or empty")
            if fm.get("status") and fm["status"] not in STATUSES:
                rep.error(rel, 1, "status", f"status '{fm['status']}' is not one of {', '.join(STATUSES)}")
            if fm.get("type") and fm["type"] not in types:
                rep.error(rel, 1, "type", f"type '{fm['type']}' is not a known type; add it to extra_types if it is deliberate")
            if len(fm.get("summary", "")) > 200:
                rep.warn(rel, 1, "summary", "summary is over 200 characters; it should be one sentence an agent can route on")
            if feature and fm.get("feature") != feature:
                rep.error(rel, 1, "feature", f"frontmatter 'feature' must be {feature} to match the folder")
            if not feature and fm.get("feature"):
                rep.warn(rel, 1, "feature", "'feature' is set on a file outside docs/features/")

        name = parts[-1]
        in_decisions_dir = len(parts) > 2 and parts[1] == "decisions"
        if in_decisions_dir:
            m = re.match(r"^(D-\d+)-", name)
            if m:
                if fm.get("status") != "archived":   # a replaced decision keeps its file but loses its row
                    decision_files.append((rel, m.group(1)))
            else:
                rep.error(rel, 1, "decision-file", "long-form decision files are named D-NNN-<slug>.md")
        if len(parts) > 3 and parts[3] == "changes":
            m = re.match(r"^(CHG-\d+)-", name)
            if m and feature:
                defs.setdefault(("feature:" + feature, m.group(1)), (rel, 1))
            elif feature:
                rep.error(rel, 1, "change-file", "change files are named CHG-NNN-<slug>.md")

        product_file = len(parts) > 2 and parts[1] == "product"
        # These files only cite identifiers: the status table, and a change that names what it affects.
        refs_only = name == "work-items.md" or (len(parts) > 3 and parts[3] == "changes")
        for n, text in visible_lines(lines, body):
            if HISTORY_RX.match(text) and not cfg["allow_revision_history"]:
                rep.error(rel, n, "revision-history", "remove the revision-history section; git is the history")
            if name == "plan.md" and re.search(r"^\s*[-*]\s*\[[ xX]\]", text):
                rep.warn(rel, n, "plan-status", "a plan does not carry status marks; status lives in the tracker")
            dm = None if refs_only else DEF_RX.match(text)
            def_id = None
            if dm and dm.group(1) in prefixes and not in_decisions_dir and not (dm.group(1) == "CHG"):
                p, num = dm.group(1), dm.group(2)
                def_id = f"{p}-{num}"
                home_ok = True
                if p == "D" and rel != f"{docs}/decisions.md":
                    home_ok = False
                    rep.error(rel, n, "id-home", f"{def_id} is defined here; decisions are numbered only in {docs}/decisions.md")
                if p == "INV" and rel != f"{docs}/invariants.md":
                    home_ok = False
                    rep.error(rel, n, "id-home", f"{def_id} is defined here; invariants are numbered only in {docs}/invariants.md")
                if p == "G" and not product_file:
                    home_ok = False
                    rep.error(rel, n, "id-home", f"{def_id} is defined here; goals are numbered only in {docs}/product/")
                if p == "WP" and name != "plan.md":
                    home_ok = False
                    rep.warn(rel, n, "id-home", f"{def_id} starts a line outside plan.md; work packages are defined only in the plan")
                if p == "FEAT":
                    home_ok = False  # a feature is defined by its folder; a row naming it is a reference
                if home_ok:
                    key = (scope_of(p, rel, feature, product_file), def_id)
                    if key in defs and defs[key] != (rel, n):
                        rep.error(rel, n, "id-duplicate", f"{def_id} is already defined at {defs[key][0]}:{defs[key][1]}")
                    else:
                        defs[key] = (rel, n)
            # An acceptance criterion is defined beside its requirement: "AC-001: <scenario>".
            inline_defs = set()
            for m in ([] if refs_only else INLINE_AC_RX.finditer(text)):
                tok = f"AC-{m.group(1)}"
                inline_defs.add(m.start())
                key = (scope_of("AC", rel, feature, product_file), tok)
                if key in defs and defs[key] != (rel, n) and tok != def_id:
                    rep.error(rel, n, "id-duplicate", f"{tok} is already defined at {defs[key][0]}:{defs[key][1]}")
                else:
                    defs.setdefault(key, (rel, n))
            for m in ID_RX.finditer(text):
                p, num = m.group(1), m.group(2)
                if p in ignored:
                    continue
                if m.start() in inline_defs and len(num) == width:
                    continue
                tok = f"{p}-{num}"
                if p not in prefixes:
                    if len(num) <= 4:
                        rep.error(rel, n, "id-prefix",
                                  f"'{tok}' uses an unregistered prefix; use a registered ID or a plain number")
                    continue
                if len(num) != width:
                    fix = f": {p}-{num.zfill(width)}" if len(num) < width else ""
                    rep.error(rel, n, "id-width", f"'{tok}' must have {width} digits{fix}")
                    continue
                if tok == def_id and m.start() == text.find(tok):
                    continue
                q = re.search(r"(FEAT-\d+)/$", text[:m.start()])
                refs.append((rel, n, p, tok, feature, q.group(1) if q else None, product_file))

    for rel, did in decision_files:
        if ("project", did) not in defs:
            rep.error(rel, 1, "decision-register", f"{did} has a long-form file but no row in {docs}/decisions.md")

    # A bare ID inside a feature must mean one thing: a feature may not take a number the
    # product docs already use for the same prefix.
    for (scope, tok), (rel, n) in sorted(defs.items(), key=lambda kv: kv[1]):
        if scope != "project" and ("project", tok) in defs:
            home = defs[("project", tok)]
            rep.error(rel, n, "id-shadow",
                      f"{tok} is also defined at {home[0]}:{home[1]}, so a bare {tok} here is ambiguous; "
                      "take a number the product docs do not use (start at 101)")

    seen = set()
    for rel, n, p, tok, feature, qualified, product_file in refs:
        if p in PROJECT_SCOPED:
            ok = ("project", tok) in defs
        elif qualified:
            ok = ("feature:" + qualified, tok) in defs
        else:
            ok = (("project", tok) in defs or (feature and ("feature:" + feature, tok) in defs)
                  or ("file:" + rel, tok) in defs)
        if not ok and (rel, tok) not in seen:
            seen.add((rel, tok))
            hint = "" if feature or p in PROJECT_SCOPED or qualified else " (outside its feature folder, cite it as FEAT-NNN/" + tok + ")"
            rep.warn(rel, n, "id-unresolved", f"{tok} is referenced but not defined where this file can see it{hint}")
    return rep, len(files)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("root", nargs="?", default=".")
    ap.add_argument("--json", action="store_true", help="machine-readable output")
    args = ap.parse_args()
    root = os.path.abspath(args.root)
    rep, nfiles = lint(root)
    errors = [i for i in rep.items if i["level"] == "error"]
    warnings = [i for i in rep.items if i["level"] == "warning"]
    if args.json:
        print(json.dumps({"files": nfiles, "errors": len(errors), "warnings": len(warnings), "items": rep.items},
                         ensure_ascii=False, indent=2))
    else:
        for i in sorted(rep.items, key=lambda x: (x["path"], x["line"])):
            print(f"{i['path']}:{i['line']}: {i['level']}[{i['code']}] {i['message']}")
        print(f"{nfiles} files checked: {len(errors)} errors, {len(warnings)} warnings")
    sys.exit(1 if errors else 0)


if __name__ == "__main__":
    main()
