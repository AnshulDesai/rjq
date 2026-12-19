#!/usr/bin/env bash
# YAML tests: `--from yaml` on every case in tests/fmt/yaml/read, and `--to yaml` on the values in
# tests/fmt/yaml/write, and both on the read cases in roundtrip.list, against outputs from jaq 3.2. Usage: yaml.sh [rjq]; exits 1 on any difference.
set -u
repo=$(cd "$(dirname "$0")/../.." && pwd)
rjq=${1:-$repo/target/release/rjq}
dir=$repo/tests/fmt/yaml
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail=0

# Each case prints as `== name exit-code`, then its stdout, then its stderr.
for f in "$dir"/read/*.yaml; do
    name=$(basename "$f" .yaml)
    "$rjq" --from yaml -c . "$f" > "$tmp/out" 2> "$tmp/err"
    code=$?
    printf '== %s %s\n' "$name" "$code"
    cat "$tmp/out"
    # Error prefixes differ between rjq and jaq; only the message is compared.
    sed -E 's/^(jq: parse error: |jq: error( \(at [^)]*\))?: |Error: failed to parse: |Error: )//' "$tmp/err"
done > "$tmp/read.actual"
if ! diff -u "$dir/read.expected" "$tmp/read.actual" > "$tmp/read.diff"; then
    head -n 60 "$tmp/read.diff"
    fail=1
fi
reads=$(ls "$dir"/read/*.yaml | wc -l)

writes=0
unset JQ_COLORS
for spec in "default:" "compact:-c" "indent4:--indent 4" "tab:--tab" "sorted:-S -c" "color:-C" "color-compact:-C -c"; do
    name=${spec%%:*}
    # shellcheck disable=SC2086
    "$rjq" --to yaml ${spec#*:} . "$dir/write/values.json" > "$tmp/$name.yaml" 2>&1
    if ! diff -u "$dir/write/$name.yaml" "$tmp/$name.yaml" > "$tmp/$name.diff"; then
        head -n 40 "$tmp/$name.diff"
        fail=1
    fi
    writes=$((writes + 1))
done
# shellcheck disable=SC2046
"$rjq" --from yaml --to yaml . $(sed "s|^|$dir/read/|" "$dir/roundtrip.list") 2>&1 | sed -E 's/^(jq: parse error: |jq: error( \(at [^)]*\))?: |Error: failed to parse: |Error: )//' > "$tmp/roundtrip.yaml"
if ! diff -u "$dir/roundtrip.expected" "$tmp/roundtrip.yaml" > "$tmp/roundtrip.diff"; then
    head -n 40 "$tmp/roundtrip.diff"
    fail=1
fi

if [ $fail -eq 0 ]; then
    echo "yaml: $reads read cases, $writes write layouts and the round trip match"
fi
exit $fail
