#!/usr/bin/env bash
# Runs jq's shell tests (tests/upstream/shtest) against rjq. Usage: shtest.sh [rjq]
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
rjq=${1:-$repo/target/release/rjq}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# shtest expects to live in a tests/ directory under the jq tree; a symlink breaks its "..".
cp -r "$repo/tests/upstream" "$tmp/tests"
JQ=$rjq sh "$tmp/tests/shtest"
