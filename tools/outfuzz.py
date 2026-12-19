#!/usr/bin/env python3
"""Runs programs from jq's test files on random and mutated inputs and compares rjq with jq.

Usage: outfuzz.py [SEED [COUNT [rjq]]] (default seed 1, count 2000). Compares exit code, stdout and stderr byte for byte.
"""
import json
import os
import random
import subprocess
import sys

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TESTS = os.path.join(REPO, "tests/upstream")
RJQ = sys.argv[3] if len(sys.argv) > 3 else os.path.join(REPO, "target/release/rjq")
ENV = {"PATH": os.environ.get("PATH", "/usr/bin"), "LC_ALL": "C.UTF-8", "HOME": "/nonexistent", "TZ": "UTC"}
# Programs whose output depends on the clock, the environment or the binary.
SKIP = ["now", "env", "$ENV", "input_filename", "get_search_list", "localtime", "strflocaltime", "mktime",
        "$__prog", "get_jq_origin", "get_prog_origin", "builtins", "have_", "$__loc__", "splits(", "@sh"]
# COMPAT.md differences: @urid and empty regex matches on non-ASCII text.
KNOWN = ["@urid", "match(", "gsub(", "sub(", "splits", "scan(", "capture(", "split("]
FLAGS = [[], [], [], ["-r"], ["-S"], ["--tab"], ["-s"], ["-a"], ["-j"], ["--seq"], ["--indent", "1"], ["-e"]]
STRINGS = ["", "a", "abc", "é", "日本", "\u0000", "a\"b", "\\", "\n\t", "😀", "\ud83d", "1", "null", "true",
           "2015-03-05T23:51:47Z", "a,b,c", "  x  ", "aAbB", "foo bar"]
NUMBERS = [0, -0.0, 1, -1, 1.5, 2 ** 53, 2 ** 53 + 1, 10 ** 20, -(10 ** 20), 1e-7, 1e300, 0.1, 3.0, 1e1000]


def cases():
    out = []
    for name in ["jq.test", "man.test", "onig.test", "base64.test", "uri.test"]:
        lines = open(os.path.join(TESTS, name), encoding="utf-8", errors="replace").read().split("\n")
        i = 0
        while i < len(lines):
            l = lines[i]
            if l.startswith("%%FAIL"):
                while i < len(lines) and lines[i].strip():
                    i += 1
                continue
            if l.strip() and not l.startswith("#") and i + 1 < len(lines):
                if not any(s in l for s in SKIP):
                    out.append((l, lines[i + 1]))
                while i < len(lines) and lines[i].strip():
                    i += 1
            i += 1
    return out


def value(depth=0):
    r = random.random()
    if depth > 3 or r < 0.35:
        k = random.random()
        if k < 0.1:
            return None
        if k < 0.2:
            return random.choice([True, False])
        if k < 0.6:
            return random.choice(NUMBERS) if random.random() < 0.6 else random.randint(-1000, 1000)
        return random.choice(STRINGS)
    if r < 0.65:
        return [value(depth + 1) for _ in range(random.randint(0, 4))]
    keys = ["a", "b", "c", "foo", "bar", "", "1", "é"]
    return {random.choice(keys): value(depth + 1) for _ in range(random.randint(0, 4))}


def mutate(v, depth=0):
    if isinstance(v, list) and v and random.random() < 0.7:
        v = list(v)
        i = random.randrange(len(v))
        v[i] = mutate(v[i], depth + 1) if random.random() < 0.6 else value(depth + 1)
        return v
    if isinstance(v, dict) and v and random.random() < 0.7:
        v = dict(v)
        k = random.choice(list(v))
        v[k] = mutate(v[k], depth + 1) if random.random() < 0.6 else value(depth + 1)
        return v
    return value(depth)


def dump(v):
    s = json.dumps(v, ensure_ascii=False, allow_nan=True)
    return s.replace("Infinity", "1e1000")


def run(exe, args, data):
    try:
        r = subprocess.run([exe] + args, input=data.encode("utf-8", "surrogatepass"), capture_output=True,
                           timeout=3, env=ENV, cwd=TESTS)
        return r.returncode, r.stdout, r.stderr
    except subprocess.TimeoutExpired:
        return None


def main():
    random.seed(int(sys.argv[1]) if len(sys.argv) > 1 else 1)
    pool = cases()
    compared = differ = 0
    for _ in range(int(sys.argv[2]) if len(sys.argv) > 2 else 2000):
        prog, inp = random.choice(pool)
        r = random.random()
        if r < 0.5:
            try:
                data = dump(mutate(json.loads(inp)))
            except ValueError:
                data = inp
        elif r < 0.8:
            data = dump(value())
        else:
            data = inp
        if any(k in prog for k in KNOWN) and not data.isascii():
            continue
        args = ["-L", "modules", "-c"] + random.choice(FLAGS) + [prog]
        a = run("jq", args, data)
        if a is None:
            continue
        b = run(RJQ, args, data)
        compared += 1
        if a != b:
            differ += 1
            if differ <= 10:
                print("args:", args[3:], "input:", data[:200])
                print("  jq : %s %r %r" % (a[0], a[1][:300], a[2][:300]))
                print("  rjq: %s %r %r" % (b[0], b[1][:300], b[2][:300]) if b else "  rjq: timeout")
    print("compared %d, differ %d" % (compared, differ))
    sys.exit(1 if differ else 0)


main()
