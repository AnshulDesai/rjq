#!/usr/bin/env python3
"""Fail on long comment blocks and comment-heavy files in src/."""
import pathlib
import sys

MAX_BLOCK = 2
MAX_RATIO = 0.15

def check(path):
    problems = []
    lines = path.read_text().splitlines()
    code = comments = run = 0
    start = 0
    for n, line in enumerate(lines, 1):
        s = line.strip()
        is_comment = s.startswith("//")
        if is_comment:
            comments += 1
            if run == 0:
                start = n
            run += 1
        else:
            if run > MAX_BLOCK:
                problems.append(f"{path}:{start}: comment block of {run} lines")
            run = 0
            if s:
                code += 1
    if run > MAX_BLOCK:
        problems.append(f"{path}:{start}: comment block of {run} lines")
    total = code + comments
    if total > 40 and comments / total > MAX_RATIO:
        problems.append(f"{path}: comments are {comments * 100 // total}% of lines")
    return problems

def main():
    root = pathlib.Path(__file__).resolve().parent.parent / "src"
    problems = []
    for path in sorted(root.rglob("*.r[st]")):
        problems += check(path)
    for p in problems:
        print(p)
    return 1 if problems else 0

if __name__ == "__main__":
    sys.exit(main())
