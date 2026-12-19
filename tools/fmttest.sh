#!/usr/bin/env bash
# Runs every format test script, tests/fmt/*.sh, against rjq. Usage: fmttest.sh [rjq]
set -u
repo=$(cd "$(dirname "$0")/.." && pwd)
rjq=${1:-$repo/target/release/rjq}
failed=0
for t in "$repo"/tests/fmt/*.sh; do
  if ! bash "$t" "$rjq"; then
    failed=$((failed + 1))
  fi
done
if [ "$failed" != 0 ]; then
  echo "fmttest: $failed script(s) failed"
  exit 1
fi
echo "fmttest: all passed"
