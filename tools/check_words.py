#!/usr/bin/env python3
"""Report uses of the words the glossary says not to use.

Reads the "Do not say" column of docs/product/glossary.md. An entry with a condition in
brackets, such as "containment (for `none` and `worktree`)", needs judgement and is listed
as not checked. A word joined to another by a hyphen ("chat-room") is a different word and
is not reported.

Scanned: AGENTS.md and every .md file under docs/, except the glossary itself, research
notes (dated evidence that may quote the words) and files whose status is archived.

Usage: python3 tools/check_words.py <repo>
Exit status: 0 when nothing is found, 1 otherwise.
"""
import pathlib
import re
import sys

GLOSSARY = pathlib.Path("docs/product/glossary.md")
SKIP_DIRS = (pathlib.Path("docs/research"),)


def forbidden_words(glossary: pathlib.Path):
    checked, unchecked = {}, []
    for line in glossary.read_text(encoding="utf-8").splitlines():
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) != 3 or cells[0] in ("Term", "") or set(cells[0]) <= set("-: "):
            continue
        term, avoid = cells[0], cells[2]
        for entry in (e.strip() for e in avoid.split(",")):
            if not entry:
                continue
            if "(" in entry:
                unchecked.append(f"{entry} (use: {term})")
            else:
                checked.setdefault(entry.lower(), []).append(term)
    return checked, unchecked


def files_to_scan(root: pathlib.Path):
    yield root / "AGENTS.md"
    for path in sorted((root / "docs").rglob("*.md")):
        rel = path.relative_to(root)
        if rel == GLOSSARY or any(d in rel.parents for d in SKIP_DIRS):
            continue
        head = path.read_text(encoding="utf-8")[:600]
        if re.search(r"^status:\s*archived\s*$", head, re.M):
            continue
        yield path


def main() -> int:
    root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".").resolve()
    checked, unchecked = forbidden_words(root / GLOSSARY)
    patterns = {
        w: re.compile(rf"(?<![\w-]){re.escape(w)}(?![\w-])", re.I) for w in checked
    }
    found = 0
    for path in files_to_scan(root):
        if not path.exists():
            continue
        for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            for word, rx in patterns.items():
                if rx.search(line):
                    found += 1
                    rel = path.relative_to(root)
                    print(f"{rel}:{n}: '{word}' is not used here; say {' or '.join(checked[word])}")
    for entry in unchecked:
        print(f"not checked, needs judgement: {entry}")
    print(f"{len(checked)} words checked: {found} found")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
