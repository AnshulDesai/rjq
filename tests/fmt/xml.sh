#!/usr/bin/env bash
# Runs the XML cases in tests/fmt/xml and diffs the transcript with tests/fmt/xml.expected.
# Each NAME.xml runs with `--from xml -c .` and `--from xml --to xml .`; each w-NAME.json
# runs with `--to xml .`. Error messages are compared without their "Error: " style prefixes.
# Usage: xml.sh [rjq]   (UPDATE=1 rewrites the expected file)
set -u
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
bin=${1:-$repo/target/release/rjq}
fmt=xml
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
