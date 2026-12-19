#!/usr/bin/env bash
# Checks --from/--to flag handling, -i and -o against expected files and output. Usage: cli.sh [rjq]
set -u
here=$(cd "$(dirname "$0")" && pwd)
rjq=${1:-$here/../../target/release/rjq}
[ -n "$rjq" ] || rjq=$here/../../target/release/rjq
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp" || exit 1
pass=0
fail=0

# expect NAME WANT GOT
expect() {
  if [ "$2" = "$3" ]; then
    pass=$((pass + 1))
  else
    fail=$((fail + 1))
    printf 'FAIL: %s\n  want: %q\n  got:  %q\n' "$1" "$2" "$3"
  fi
}

# Output flags: the last of --to, -r, -j and --raw-output0 wins, as in jaq.
expect "--to raw" "x" "$(echo '"x"' | "$rjq" --to raw .)"
expect "-r --to json" '"x"' "$(echo '"x"' | "$rjq" -r --to json .)"
expect "--to json -r" "x" "$(echo '"x"' | "$rjq" --to json -r .)"
expect "--to csv -r" "x" "$(echo '"x"' | "$rjq" --to csv -r .)"
expect "-j --to json" '"x""y"' "$(echo '"x" "y"' | "$rjq" -j --to json .)"
expect "--raw-output0 --to json" '"x"' "$(echo '"x"' | "$rjq" --raw-output0 --to json .)"
expect "--raw-output0 -r keeps NUL" "x." "$(echo '"x"' | "$rjq" --raw-output0 -r . | tr '\0' .)"
expect "--to raw0" "x.1." "$(echo '"x" 1' | "$rjq" --to raw0 . | tr '\0' .)"
expect "-R --from json" "1" "$(echo 1 | "$rjq" -R --from json .)"
expect "--from csv -R" '"a,b"' "$(echo a,b | "$rjq" --from csv -R .)"
expect "--from raw" '"a"' "$(echo a | "$rjq" --from raw .)"
expect "bad format" "jq: --from expects a data format (possible values: raw, raw0, json, cbor, yaml, toml, xml, csv, tsv)" "$("$rjq" --from nope . 2>&1 | head -1)"
expect "bad format exit" "2" "$("$rjq" --to nope . > /dev/null 2>&1; echo $?)"
expect "-o needs a path" "jq: -o expects a path" "$("$rjq" . -o 2>&1 | head -1)"
expect "help lists --from" "1" "$("$rjq" --help | grep -c -- '--from format')"
expect "no extension guess without -i" '[1]' "$(printf '1\n' > in.csv; "$rjq" -c '[.]' in.csv)"

# -o writes the file only after a clean run, in the format of its extension.
echo '1 2' > f.json
"$rjq" -c -o out.json '[.]' f.json
expect "-o" $'[1]\n[2]' "$(cat out.json)"
"$rjq" -o out.csv '[.]' f.json
expect "-o picks csv" $'1\n2' "$(cat out.csv)"
"$rjq" -r -o out2.csv '"a"' f.json
expect "-r beats -o's extension" $'a\na' "$(cat out2.csv)"
"$rjq" -o bad.json '1, error("x")' f.json 2> /dev/null
expect "-o after an error" "no file" "$([ -e bad.json ] && echo file || echo "no file")"
"$rjq" -o halted.json 'halt' f.json
expect "-o after halt" "no file" "$([ -e halted.json ] && echo file || echo "no file")"
echo old > keep.json
chmod 600 keep.json
"$rjq" -o keep.json '.' f.json
expect "-o keeps the mode" "600" "$(stat -c %a keep.json)"
expect "-o into a missing dir" "jq: error: Could not open nodir/x.json: No such file or directory" "$("$rjq" -o nodir/x.json . f.json 2>&1)"
expect "no temp files left" "f.json in.csv keep.json out.csv out.json out2.csv" "$(ls -A | tr '\n' ' ' | sed 's/ $//')"

# -i rewrites each file on its own, keeps its mode, and stops at the first failure.
mkdir ip && cd ip || exit 1
echo '{"a":1}' > a.json
echo '[2]' > b.json
chmod 640 b.json
"$rjq" -i -c '.' a.json b.json
expect "-i" $'{"a":1}\n[2]' "$(cat a.json b.json)"
expect "-i keeps the mode" "640" "$(stat -c %a b.json)"
echo 1 > c.json
echo '"x"' > d.json
echo 3 > e.json
"$rjq" -i '.+1' c.json d.json e.json 2> /dev/null
expect "-i exit code" "5" "$("$rjq" -i '.+1' d.json > /dev/null 2>&1; echo $?)"
expect "-i stops at an error" $'2\n"x"\n3' "$(cat c.json d.json e.json)"
echo '1 2' > s.json
"$rjq" -i -s -c . s.json
expect "-i -s" "[1,2]" "$(cat s.json)"
echo 5 > h.json
"$rjq" -i halt h.json
expect "-i after halt" "5" "$(cat h.json)"
"$rjq" -i -n -c '[inputs]' s.json h.json
expect "-i -n per file" $'[[1,2]]\n[5]' "$(cat s.json h.json)"
printf 'a,b\n1,2\n' > x.csv
"$rjq" -i 'map(. * 2? // .)' x.csv
expect "-i keeps csv" $'"aa","bb"\n2,4' "$(cat x.csv)"
printf 'a,b\n' > y.csv
"$rjq" -i -c --to json . y.csv
expect "-i --to json" '["a","b"]' "$(cat y.csv)"
echo 5 > g.json
ln -s g.json link.json
"$rjq" -i '.+1' link.json
expect "-i replaces a symlink" "regular 5 6" "$([ -L link.json ] && echo link || echo regular) $(cat g.json) $(cat link.json)"
expect "-i missing file" "jq: error: Could not open nofile.json: No such file or directory" "$("$rjq" -i . nofile.json 2>&1)"
expect "-i stdin" "2" "$(echo 1 | "$rjq" -i '.+1')"
expect "-i leaves no temp files" "a.json b.json c.json d.json e.json g.json h.json link.json s.json x.csv y.csv" "$(ls -A | tr '\n' ' ' | sed 's/ $//')"

echo "cli: $pass passed, $fail failed"
[ "$fail" = 0 ]
