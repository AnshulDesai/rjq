#!/usr/bin/env bash
# Runs each program in tests/fmt/builtins.cases with `rjq -nc` and diffs the transcript with
# tests/fmt/builtins.expected, then checks byte strings at the CLI. Usage: builtins.sh [rjq]
# UPDATE=1 rewrites the expected file; JAQ=path also lists untagged cases where jaq differs.
set -u
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
bin=${1:-$repo/target/release/rjq}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

while IFS= read -r p; do
    case $p in '#'* | '') continue ;; esac
    "$bin" -nc "$p" >"$tmp/out" 2>"$tmp/err" </dev/null
    rc=$?
    echo "== $p"
    cat "$tmp/out"
    echo "-- exit $rc"
    sed -E 's/^jq: error \(at [^)]*\): //' "$tmp/err"
done <"$here/builtins.cases" >"$tmp/got"

if [ "${UPDATE:-}" = 1 ]; then
    cp "$tmp/got" "$here/builtins.expected"
    exit 0
fi
fail=0
if ! diff -u "$here/builtins.expected" "$tmp/got"; then
    fail=1
fi

# Each check: a name, then a command whose output must be "true".
pass=0
check() {
    if [ "$(eval "$2" 2>&1)" = true ]; then
        pass=$((pass + 1))
    else
        fail=1
        echo "FAIL: $1"
    fi
}
check "raw output writes a byte string's bytes" \
    '[ "$("$bin" -nj "[255,0,104]|tobytes" | od -An -tx1 | tr -d " \n")" = ff0068 ] && echo true'
check "tocbor with -j writes CBOR" \
    '[ "$("$bin" -nj "[1,\"a\"]|tocbor" | od -An -tx1 | tr -d " \n")" = 82016161 ] && echo true'
check "CBOR byte strings survive --from cbor --to cbor" \
    '[ "$(printf "\x42\xff\x01" | "$bin" --from cbor --to cbor . | od -An -tx1 | tr -d " \n")" = 42ff01 ] && echo true'
check "CBOR byte strings read as byte strings" \
    'printf "\x42\xff\x01" | "$bin" --from cbor -c "[type, length, .[0]] == [\"string\", 2, 255]"'
check "YAML !!binary round trip" \
    '[ "$(printf "a: !!binary /w==\n" | "$bin" --from yaml --to yaml .)" = "$(printf -- "---\na: !!binary /w==\n...")" ] && echo true'
check "repl reads programs when there is no terminal (needs setsid)" \
    '! command -v setsid >/dev/null && echo true || [ "$(printf ".+1\n[.]\n" | setsid "$bin" -nc "1|repl, 9" 2>/dev/null | tr "\n" " ")" = "2 [1] 9 " ] && echo true'
check "builtins lists only jq's" \
    '"$bin" -n "builtins | length == 226 and (map(select(. == \"tobytes/0\" or . == \"fromyaml/0\")) == [])"'

if [ -n "${JAQ:-}" ]; then
    python3 - "$here/builtins.cases" "$bin" "$JAQ" <<'PY'
import json, subprocess, sys
cases, rjq, jaq = sys.argv[1:4]
def run(b, p):
    r = subprocess.run([b, "-nc", p], capture_output=True, stdin=subprocess.DEVNULL)
    return r.stdout, r.stderr.decode("utf-8", "replace").strip(), r.returncode
tagged = False
for p in open(cases).read().split("\n"):
    if p.startswith("# differs"):
        tagged = True
        continue
    if not p or p.startswith("#"):
        continue
    ao, ae, ac = run(jaq, p)
    bo, be, bc = run(rjq, p)
    if ae.startswith("Error: "):
        ae = ae[7:]
        if ae.startswith('"'):
            ae = json.loads(ae)
    be = be.replace("jq: error (at <unknown>): ", "")
    same = (ao, ac) == (bo, bc) and (ac == 0 or ae == be)
    if not same and not tagged:
        print("untagged difference from jaq:", p)
    tagged = False
PY
fi
total=$(grep -c '^== ' "$tmp/got")
if [ $fail = 0 ]; then
    echo "builtins: $total programs and $pass CLI checks match"
else
    exit 1
fi
