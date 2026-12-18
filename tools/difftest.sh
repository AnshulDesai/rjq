#!/usr/bin/env bash
# Compares rjq with jq on every program/input pair in a cases file.
# Cases file: blocks of "program" line, "input" line, blank line. Usage: difftest.sh [cases] [rjq] [jq]
set -u
cases=${1:-"$(dirname "$0")/../tests/diff/cases.txt"}
rjq=${2:-"$(dirname "$0")/../target/release/rjq"}
jq=${3:-/usr/bin/jq}
pass=0 fail=0
while IFS= read -r prog && IFS= read -r input; do
  IFS= read -r _ || true
  [ -z "$prog" ] && continue
  want=$(printf '%s' "$input" | "$jq" -c "$prog" 2>&1; echo "exit=$?")
  got=$(printf '%s' "$input" | "$rjq" -c "$prog" 2>&1; echo "exit=$?")
  if [ "$want" == "$got" ]; then
    pass=$((pass + 1))
  else
    fail=$((fail + 1))
    printf 'DIFF %s <<< %s\n  jq:  %s\n  rjq: %s\n' "$prog" "$input" "${want//$'\n'/ | }" "${got//$'\n'/ | }"
  fi
done < "$cases"
echo "$pass passed, $fail differ"
[ "$fail" -eq 0 ]
