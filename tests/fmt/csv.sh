#!/usr/bin/env bash
# Runs the CSV, TSV and raw0 cases in tests/fmt/csv against rjq. Usage: csv.sh [rjq] [--update]
# A case NAME is NAME.args (one argument per line), NAME.in (stdin, optional) and NAME.out:
# stdout, then stderr and the exit code. --update rewrites each .out from rjq's output.
set -u
here=$(cd "$(dirname "$0")" && pwd)
rjq=${1:-$here/../../target/release/rjq}
update=${2:-}
dir=$here/csv
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
pass=0
fail=0
for a in "$dir"/*.args; do
  name=${a%.args}
  mapfile -t args < "$a"
  input=/dev/null
  [ -f "$name.in" ] && input=$name.in
  "$rjq" "${args[@]}" < "$input" > "$tmp/out" 2> "$tmp/err"
  rc=$?
  { cat "$tmp/out"; echo "--- stderr"; cat "$tmp/err"; echo "--- exit $rc"; } > "$tmp/got"
  if [ "$update" = --update ]; then
    cp "$tmp/got" "$name.out"
  fi
  if cmp -s "$tmp/got" "$name.out"; then
    pass=$((pass + 1))
  else
    fail=$((fail + 1))
    echo "FAIL: ${name##*/}: rjq ${args[*]}"
    diff "$name.out" "$tmp/got" | head -10
  fi
done
echo "csv: $pass passed, $fail failed"
[ "$fail" = 0 ]
