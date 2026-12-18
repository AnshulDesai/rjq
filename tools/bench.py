#!/usr/bin/env python3
"""Times rjq against jq on common workloads and prints the speedup per case.

Usage: bench.py [rjq] [--runs N] [--only SUBSTR]. Test data goes in $BENCH_DIR (default /tmp/rjq-bench).
Each case checks that both tools print the same output before timing.
"""
import json
import os
import random
import subprocess
import sys
import time

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
args = [a for a in sys.argv[1:]]
RUNS = 3
ONLY = None
if "--runs" in args:
    i = args.index("--runs")
    RUNS = int(args[i + 1])
    del args[i:i + 2]
if "--only" in args:
    i = args.index("--only")
    ONLY = args[i + 1]
    del args[i:i + 2]
RJQ = args[0] if args else os.path.join(REPO, "target/release/rjq")
DIR = os.environ.get("BENCH_DIR", "/tmp/rjq-bench")


def data():
    os.makedirs(DIR, exist_ok=True)
    rnd = random.Random(1)
    files = {}
    path = os.path.join(DIR, "nums.json")
    if not os.path.exists(path):
        with open(path, "w") as f:
            json.dump([rnd.random() * 1000 for _ in range(1000000)], f)
    files["nums"] = path
    path = os.path.join(DIR, "lines.json")
    if not os.path.exists(path):
        with open(path, "w") as f:
            for i in range(300000):
                f.write(json.dumps({"id": i, "name": "user%d" % rnd.randint(0, 9999), "tags": ["a", "bc", "def"][: i % 4],
                                    "score": rnd.random(), "active": i % 3 == 0, "addr": {"city": "c%d" % (i % 50), "zip": "%05d" % i}}) + "\n")
    files["lines"] = path
    path = os.path.join(DIR, "big.json")
    if not os.path.exists(path):
        with open(path, "w") as f:
            json.dump([{"id": i, "name": "item %d" % i, "price": rnd.random() * 100, "qty": rnd.randint(0, 50),
                        "cat": "c%d" % (i % 20), "desc": "lorem ipsum dolor sit amet " * (i % 4)} for i in range(200000)], f, indent=2)
    files["big"] = path
    path = os.path.join(DIR, "deep.json")
    if not os.path.exists(path):
        def tree(d):
            if d == 0:
                return rnd.choice([1, "x", None, True, 2.5])
            return {"k%d" % i: tree(d - 1) for i in range(4)} if d % 2 else [tree(d - 1) for _ in range(4)]
        with open(path, "w") as f:
            json.dump(tree(9), f)
    files["deep"] = path
    path = os.path.join(DIR, "text.txt")
    if not os.path.exists(path):
        words = ["alpha", "beta", "gamma", "delta", "error", "warn", "info", "debug", "x=1", "y=22"]
        with open(path, "w") as f:
            for i in range(300000):
                f.write(" ".join(rnd.choice(words) for _ in range(8)) + "\n")
    files["text"] = path
    return files


F = data()
CASES = [
    ("pretty print", [".", F["big"]]),
    ("compact print", ["-c", ".", F["big"]]),
    ("number array", ["-c", ".", F["nums"]]),
    ("ndjson identity", ["-c", ".", F["lines"]]),
    ("field access", [".name", F["lines"]]),
    ("select + field", ["-c", "select(.active and .score > 0.5) | {id, city: .addr.city}", F["lines"]]),
    ("map + add", ["map(. * 2) | add", F["nums"]]),
    ("sort", ["sort | .[0]", F["nums"]]),
    ("group_by", ["-c", "group_by(.cat) | map({cat: .[0].cat, n: length, total: (map(.price) | add)})", F["big"]]),
    ("slurp reduce", ["-s", "map(.score) | add", F["lines"]]),
    ("tostring + join", [".[:100000] | map(tostring) | join(\",\") | length", F["nums"]]),
    ("string ops", ["-c", ".name | ascii_upcase | ltrimstr(\"USER\") | tonumber", F["lines"]]),
    ("regex test", ["select(.name | test(\"9+$\")) | .id", F["lines"]]),
    ("regex sub", ["-R", "gsub(\"[aeiou]\"; \"_\")", F["text"]]),
    ("split raw lines", ["-R", "split(\" \") | length", F["text"]]),
    ("reduce range", ["-n", "reduce range(3000000) as $i (0; . + $i)"]),
    ("range + map", ["-n", "[range(1000000)] | map(. % 7) | add"]),
    ("paths", ["[paths] | length", F["deep"]]),
    ("walk", ["-c", "walk(if type == \"number\" then . + 1 else . end) | length", F["deep"]]),
    ("update |=", ["-c", "map(.price |= floor) | length", F["big"]]),
    ("to_entries", ["-c", "with_entries(.value |= tostring) | length", F["deep"]]),
    ("tojson/fromjson", ["map(tojson | fromjson) | length", F["big"]]),
    ("stream", ["-c", "--stream", "select(length == 2) | .[1]", F["deep"]]),
    ("unique_by", ["unique_by(.qty) | length", F["big"]]),
    ("@csv", ["-r", ".[] | [.id, .name, .price] | @csv", F["big"]]),
    ("startup x200", None),
]


def run(exe, argv):
    t = time.perf_counter()
    r = subprocess.run([exe] + argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL)
    return time.perf_counter() - t, r.stdout, r.returncode


def startup(exe):
    t = time.perf_counter()
    for _ in range(200):
        subprocess.run([exe, "-n", "1"], stdout=subprocess.DEVNULL)
    return time.perf_counter() - t


def main():
    rows = []
    for name, argv in CASES:
        if ONLY and ONLY not in name:
            continue
        if argv is None:
            j = min(startup("jq") for _ in range(RUNS))
            r = min(startup(RJQ) for _ in range(RUNS))
            same = True
        else:
            jt, jo, jc = run("jq", argv)
            rt, ro, rc = run(RJQ, argv)
            same = (jo, jc) == (ro, rc)
            j = min([jt] + [run("jq", argv)[0] for _ in range(RUNS - 1)])
            r = min([rt] + [run(RJQ, argv)[0] for _ in range(RUNS - 1)])
        rows.append((name, j, r, same))
        print("%-18s jq %7.3fs  rjq %7.3fs  %5.2fx%s" % (name, j, r, j / r, "" if same else "  OUTPUT DIFFERS"), flush=True)
    jt = sum(x[1] for x in rows)
    rt = sum(x[2] for x in rows)
    print("%-18s jq %7.3fs  rjq %7.3fs  %5.2fx" % ("total", jt, rt, jt / rt))


main()
