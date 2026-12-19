#!/usr/bin/env bash
# Runs the TOML cases in tests/fmt/toml and diffs the transcript with tests/fmt/toml.expected.
# Each NAME.toml runs with `--from toml -c .` and `--from toml --to toml .`; each w-NAME.json
# runs with `--to toml .`. Error messages are compared without their "Error: " style prefixes.
# Usage: toml.sh [rjq]   (UPDATE=1 rewrites the expected file)
set -u
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
bin=${1:-$repo/target/release/rjq}
fmt=toml
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

one() {
    local f=$1
    shift
    "$bin" "$@" "$f" >"$tmp/out" 2>"$tmp/err"
    local rc=$?
    echo "== $(basename "$f") $*"
    cat "$tmp/out"
    if [ $rc = 0 ]; then echo "-- ok"; else echo "-- error"; fi
    sed -E 's/^(jq: error( \(at [^)]*\))?: |jq: parse error: |Error: )//; s/^failed to parse: //' "$tmp/err"
}

for f in "$here/$fmt"/*; do
    case $f in
    *.json) one "$f" --to $fmt . ;;
    *) one "$f" --from $fmt -c . ; one "$f" --from $fmt --to $fmt . ;;
    esac
done >"$tmp/got"

if [ "${UPDATE:-}" = 1 ]; then
    cp "$tmp/got" "$here/$fmt.expected"
    exit 0
fi
if diff -u "$here/$fmt.expected" "$tmp/got"; then
    echo "$fmt: $(grep -c '^== ' "$tmp/got") runs, all match"
else
    exit 1
fi
