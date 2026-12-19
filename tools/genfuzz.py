#!/usr/bin/env python3
"""Generates random jq programs, inputs and flags, and compares rjq with jq byte for byte.

Usage: genfuzz.py [SEED [COUNT [rjq]]] (default seed 1, count 2000). Compares exit code, stdout and stderr.
"""
import json
import os
import random
import subprocess
import sys

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RJQ = sys.argv[3] if len(sys.argv) > 3 else os.path.join(REPO, "target/release/rjq")
ENV = {"PATH": os.environ.get("PATH", "/usr/bin"), "LC_ALL": "C.UTF-8", "HOME": "/nonexistent", "TZ": "UTC"}
# Clock, environment, binary and input-position dependent, or listed in COMPAT.md.
SKIP = {"now", "env", "input_filename", "get_search_list", "get_jq_origin", "get_prog_origin", "builtins",
        "have_decnum", "have_literal_numbers", "modulemeta", "input_line_number", "localtime", "mktime",
        "strflocaltime", "halt", "halt_error", "input", "inputs", "stderr", "debug", "gamma", "lgamma",
        "lgamma_r", "tgamma", "significand", "drem", "nexttoward", "scalb", "scalbln", "exp10"}
FORMATS = ["@text", "@json", "@html", "@uri", "@csv", "@tsv", "@sh", "@base64", "@base64d"]


def builtins():
    out = subprocess.run(["jq", "-nr", "builtins[]"], capture_output=True, text=True).stdout.split()
    fns = []
    for b in out:
        name, arity = b.rsplit("/", 1)
        if name not in SKIP and not name.startswith("_"):
            fns.append((name, int(arity)))
    return sorted(fns)


FNS = builtins()
STRS = ['""', '"a"', '"abc"', '"a,b"', '"é"', '"日本"', '"\\u0000"', '"1"', '"a b"', '"%41"', '"aGk="', '"ab"',
        '"2015-03-05T23:51:47Z"', '"%Y-%m-%d"', '"[a-z]+"', '"(?<x>a)"', '"g"', '"x"', '"null"', '"1.5"']
NUMS = ["0", "1", "-1", "2", "3", "0.5", "1.5", "-2.5", "10", "100", "1e3", "1e-3", "1e1000", "-0", "9007199254740993",
        "100000000000000000000", "nan", "infinite"]


def lit():
    r = random.random()
    if r < 0.3:
        return random.choice(STRS)
    if r < 0.6:
        return random.choice(NUMS)
    return random.choice(["null", "true", "false", "[]", "{}", "[1,2,3]", '{"a":1,"b":[2]}', '[["a",1],["b",2]]',
                          '[{"key":"a","value":1}]', '"a" as $x | $x'])


def path():
    return random.choice([".", ".a", ".b", ".[0]", ".[-1]", ".[1:]", ".[:2]", ".a.b", '.["a"]', ".[]", ".[]?", ".a?",
                          "..", ".[0].a", ".[1:3]"])


def expr(d=0):
    r = random.random()
    if d > 3 or r < 0.25:
        return random.choice([path(), lit()])
    if r < 0.5:
        name, n = random.choice(FNS)
        if n == 0:
            return name
        return "%s(%s)" % (name, "; ".join(expr(d + 1) for _ in range(n)))
    if r < 0.62:
        op = random.choice(["|", ",", "+", "-", "*", "/", "%", "==", "!=", "<", "<=", ">", ">=", "and", "or", "//"])
        return "(%s %s %s)" % (expr(d + 1), op, expr(d + 1))
    if r < 0.67:
        return "[%s]" % expr(d + 1)
    if r < 0.72:
        return "{a: %s, (%s|tostring): %s}" % (expr(d + 1), expr(d + 1), expr(d + 1))
    if r < 0.76:
        return "(if %s then %s else %s end)" % (expr(d + 1), expr(d + 1), expr(d + 1))
    if r < 0.8:
        return "try %s catch ." % expr(d + 1)
    if r < 0.83:
        return "reduce %s as $x (%s; . + $x)" % (expr(d + 1), expr(d + 1))
    if r < 0.86:
        return '"x\\(%s)y"' % expr(d + 1)
    if r < 0.89:
        return "%s %s" % (random.choice(FORMATS), random.choice(['"\\(.)"', ""]))
    if r < 0.92:
        return "(%s) as [$p, $q] | [$q, $p]" % expr(d + 1)
    if r < 0.95:
        return "%s |= %s" % (path(), expr(d + 1))
    if r < 0.97:
        return "label $out | foreach %s as $i (0; . + 1; if . > 3 then ., break $out else . end)" % expr(d + 1)
    return "%s?" % expr(d + 1)


def value(d=0):
    r = random.random()
    if d > 3 or r < 0.4:
        return random.choice([None, True, False, 0, 1, -1, 1.5, 2 ** 53 + 1, 10 ** 20, 1e-5, "a", "", "é", "a,b", "1",
                              "2015-03-05T23:51:47Z", "x\ty", "日本"])
    if r < 0.7:
        return [value(d + 1) for _ in range(random.randint(0, 4))]
    return {random.choice(["a", "b", "c", "key", "value", "", "é"]): value(d + 1) for _ in range(random.randint(0, 3))}


def text_input():
    vals = [json.dumps(value(), ensure_ascii=random.random() < 0.3) for _ in range(random.randint(1, 3))]
    s = random.choice(["\n", " ", "", "\r\n"]).join(vals)
    r = random.random()
    if r < 0.08:
        s = s[: random.randint(0, len(s))]
    elif r < 0.14:
        k = random.randint(0, len(s))
        s = s[:k] + random.choice(["}", "]", ",", ":", "x", "'", "\\", "nul", "1e", "-"]) + s[k:]
    elif r < 0.17:
        s = random.choice(["NaN", "nan", "[nan]", "Infinity", "-1e1000", "01", "1.", ".5", "[1,]", "{\"a\"}", '"\\ud800"'])
    return s + random.choice(["\n", "", " "])


def flags():
    f = []
    for flag in ["-c", "-c", "-r", "-j", "-a", "-S", "-s", "-n", "-R", "--stream", "--seq", "-e", "--tab", "-C",
                 "--stream-errors", "--raw-output0"]:
        if random.random() < 0.08:
            f.append(flag)
    if random.random() < 0.1:
        f += ["--indent", str(random.randint(0, 7))]
    if random.random() < 0.15:
        f += ["--arg", "v", random.choice(["a", "1", "é"])]
    if random.random() < 0.1:
        f += ["--argjson", "j", random.choice(["1", "[1,2]", '{"a":1}', "nul"])]
    return f


def run(exe, args, data):
    try:
        r = subprocess.run([exe] + args, input=data.encode("utf-8", "surrogatepass"), capture_output=True, timeout=3, env=ENV)
        return r.returncode, r.stdout[:200000], r.stderr[:20000]
    except subprocess.TimeoutExpired:
        return None


def main():
    random.seed(int(sys.argv[1]) if len(sys.argv) > 1 else 1)
    compared = differ = 0
    for _ in range(int(sys.argv[2]) if len(sys.argv) > 2 else 2000):
        prog = expr()
        if random.random() < 0.1:
            prog = "$v as $w | " + prog if random.random() < 0.5 else prog
        args = flags() + [prog]
        if random.random() < 0.05:
            args += ["--args", "a", "b"] if random.random() < 0.5 else ["--jsonargs", "1", '{"a":2}']
        data = text_input()
        a = run("jq", args, data)
        if a is None:
            continue
        b = run(RJQ, args, data)
        compared += 1
        if a != b:
            differ += 1
            if differ <= 12:
                print("args:", args, "input:", repr(data[:200]))
                print("  jq : %s %r %r" % (a[0], a[1][:300], a[2][:300]))
                print("  rjq: %s" % "timeout" if b is None else "  rjq: %s %r %r" % (b[0], b[1][:300], b[2][:300]))
    print("compared %d, differ %d" % (compared, differ))
    sys.exit(1 if differ else 0)


main()
