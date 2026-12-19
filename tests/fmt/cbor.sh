#!/usr/bin/env bash
# Runs the CBOR cases in tests/fmt/cbor against rjq, then deep and round-trip checks. Usage: cbor.sh [rjq] [--update]
# A case NAME is NAME.args (one argument per line), NAME.in (stdin, optional) and NAME.out:
# stdout, then stderr and the exit code. --update rewrites each .out from rjq's output.
set -u
here=$(cd "$(dirname "$0")" && pwd)
rjq=${1:-$here/../../target/release/rjq}
update=${2:-}
dir=$here/cbor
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
# Each check: a name, then a command whose output must be "true".
check() {
  if [ "$(eval "$2" 2>&1)" = true ]; then
    pass=$((pass + 1))
  else
    fail=$((fail + 1))
    echo "FAIL: $1"
  fi
}
check "deep read" "head -c 200000 /dev/zero | tr '\\0' '\\201' > '$tmp/deep'; printf '\\366' >> '$tmp/deep'; '$rjq' --from cbor 'tojson | length == 400004' '$tmp/deep'"
check "deep write" "'$rjq' -n --to cbor 'reduce range(200000) as \$i (0; [.])' | '$rjq' --from cbor 'tojson | length == 400001'"
check "round trip" "'$rjq' --to cbor . '$dir/roundtrip.json' | '$rjq' --from cbor -c . > '$tmp/rt'; '$rjq' -c . '$dir/roundtrip.json' | cmp -s - '$tmp/rt' && echo true"
check "huge length" "printf '\\233\\377\\377\\377\\377\\377\\377\\377\\377\\001' | '$rjq' --from cbor . 2>&1 | grep -q 'failed to fill whole buffer' && echo true"
echo "cbor: $pass passed, $fail failed"
[ "$fail" = 0 ]
