#!/usr/bin/env python3
"""Writes each proved crate's gen/lib.rs: its src/lib.rt without contracts, for the cargo build.

Usage: tools/strip_contracts.py [--check]. With --check, fails if any gen/lib.rs is stale.
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
HEADER = "// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.\n"
MARKS = re.compile(r"^[ \t]*#!?\[(total|never_panics|partial|unconfined|dialect\([^)]*\))\][ \t]*\n", re.M)
CLAUSE = re.compile(r"\b(requires|ensures)\b(\s+[\w-]+)?\s*\{")
PROVE = re.compile(r"\bprove!\s*\{")
GHOST_USE = re.compile(r"\bghost\s*\{")


def close(text, at):
    """The index just past the brace that matches the `{` at `at`."""
    depth = 0
    for i in range(at, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return i + 1
    raise SystemExit("unbalanced braces")


def cut(text, pattern, then=""):
    """Removes each match of `pattern` through its braced block, and `then` if it follows."""
    while True:
        m = pattern.search(text)
        if not m:
            return text
        end = close(text, m.end() - 1)
        if then and text.startswith(then, end):
            end += len(then)
        start = text.rfind("\n", 0, m.start()) + 1
        line_start_blank = text[start:m.start()].strip() == ""
        stop = end
        if line_start_blank and text.startswith("\n", end):
            stop = end + 1
            text = text[:start] + text[stop:]
        else:
            text = text[:m.start()].rstrip(" ") + text[end:]


def strip(src):
    text = MARKS.sub("", src)
    text = cut(text, CLAUSE)
    text = cut(text, PROVE, ";")
    text = cut(text, GHOST_USE, ";")
    return HEADER + text


def main():
    check = "--check" in sys.argv[1:]
    stale = []
    for rt in sorted(ROOT.glob("proved/*/src/lib.rt")):
        out = rt.parent.parent / "gen" / "lib.rs"
        want = strip(rt.read_text())
        if check:
            if not out.exists() or out.read_text() != want:
                stale.append(str(out.relative_to(ROOT)))
        else:
            out.parent.mkdir(exist_ok=True)
            out.write_text(want)
    if stale:
        print("stale, run tools/strip_contracts.py: " + ", ".join(stale))
        sys.exit(1)


if __name__ == "__main__":
    main()
