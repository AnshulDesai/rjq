#!/usr/bin/env python3
"""Mutates programs from jq's test files and checks rjq's compile errors match jq's byte for byte.

Usage: errfuzz.py SEED COUNT [rjq]. Differences from jq's binder ("is not defined") are counted apart.
"""
import os
import random
import subprocess
import sys

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RJQ = sys.argv[3] if len(sys.argv) > 3 else os.path.join(REPO, "target/release/rjq")
ENV = {"PATH": os.environ.get("PATH", "/usr/bin"), "LC_ALL": "C.UTF-8", "HOME": "/nonexistent"}
PIECES = list("()[]{}|,;:.?$@\"\\+-*/%=<>#\n ") + [
    "if", "then", "else", "elif", "end", "try", "catch", "reduce", "foreach", "as", "def", "import",
    "include", "module", "label", "break", "$__loc__", "..", "?//", "//", "|=", "and", "or", "\\(",
    "1", "\"a\"", ".a", "$x", "f", "é",
]


def seeds():
    out = []
    for name in ["jq.test", "man.test", "onig.test"]:
        lines = open(os.path.join(REPO, "tests/upstream", name), encoding="utf-8", errors="replace").read().split("\n")
        i = 0
        while i < len(lines):
            if lines[i].startswith("%%FAIL"):
                out.append(lines[i + 1])
                i += 2
                continue
            if lines[i].strip() and not lines[i].startswith("#"):
                out.append(lines[i])
                while i < len(lines) and lines[i].strip():
                    i += 1
            i += 1
    return out


def mutate(s):
    s = list(s)
    for _ in range(random.randint(1, 3)):
        k = random.randint(0, len(s))
        r = random.random()
        if r < 0.4 and s:
            del s[min(k, len(s) - 1)]
        elif r < 0.8:
            s[k:k] = list(random.choice(PIECES))
        elif s:
            a, b = min(k, len(s) - 1), random.randint(0, len(s) - 1)
            s[a], s[b] = s[b], s[a]
    return "".join(s)


def run(exe, prog):
    try:
        r = subprocess.run([exe, "-n", prog], stdin=subprocess.DEVNULL, capture_output=True, timeout=2, env=ENV)
        return r.returncode, r.stderr
    except subprocess.TimeoutExpired:
        return None, b""


def main():
    random.seed(int(sys.argv[1]))
    pool = seeds()
    compared = differ = binder = 0
    for i in range(int(sys.argv[2])):
        prog = mutate(random.choice(pool)) if i % 10 else random.choice(pool)
        jc, je = run("jq", prog)
        if jc is None:
            continue
        rc, re_ = run(RJQ, prog)
        compared += 1
        if (jc == 3 or rc == 3) and (jc, je) != (rc, re_):
            if b"is not defined" in je + re_:
                binder += 1
                continue
            differ += 1
            if differ <= 10:
                print("program:", repr(prog))
                print("  jq  %s: %s" % (jc, je.decode(errors="replace")))
                print("  rjq %s: %s" % (rc, re_.decode(errors="replace")))
    print("compared %d, differ %d, binder-only %d" % (compared, differ, binder))
    sys.exit(1 if differ else 0)


main()
