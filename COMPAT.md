# Differences from jq 1.8.1

rjq matches jq 1.8.1 by default. It differs only where jq is clearly wrong or limited.

| Area | jq 1.8.1 | rjq | Why |
|---|---|---|---|
| `--strict` | not available | rejects number literals that aren't JSON (`01`, `1.`, `.5`, `nan`) | Opt-in, so jq's lenient default still works ([jq#2414](https://github.com/jqlang/jq/issues/2414), [jq#1389](https://github.com/jqlang/jq/issues/1389)) |
| Printing values nested deeper than 256 | prints `<skipped: too deep>` | prints the value | jq's printer recurses; rjq's doesn't |
| Deep recursion in jq programs | can crash with a stack overflow | bounded only by memory | rjq's interpreter keeps its stacks on the heap |
| `@base32`, `@base32d` | not available | available | jq 1.7 had them |
| Regexes that backtrack exponentially, like `(a+)+$` | fails with `retry-limit-in-match over` | answers in linear time | rjq memoizes the backtracker for patterns without backreferences or lookaround |
| Regex step limit on other patterns | Oniguruma's retry limit | a step budget that scales with input size | Large inputs no longer fail at a fixed limit |
| `"l"` (longest) regex flag | not always the longest (`"aaa"\|match("a+?";"l")` gives length 2) | the longest match | Oniguruma quirk |
| `@urid` on non-ASCII text | turns each byte into U+FFFD (`"é" \| @urid` gives `"��"`) | leaves text without `%` escapes as is | Only `%XX` escapes are decoded |
| `@urid` on text with a NUL character | stops at the NUL (`"a\u0000b" \| @urid` gives `"a"`) | keeps the whole string (`"a\u0000b"`) | jq decodes into a C string |
| Empty regex matches in non-ASCII text | matches inside a character's bytes (`"日本" \| [match(""; "g").offset]` gives `[0,1,1,1,2,2,2]`) | one match per character boundary (`[0,1,2]`) | Affects `match`, `gsub`, `splits` and the like with empty matches |
| Results and errors sent to the same file (`> out 2>&1`) | errors can come before earlier results, because stdout is buffered | in the order they happen | Each stream on its own is identical |
| NUL bytes in JSON input | accepted inside a number and cut there (`1\u0000.5` reads as `1`); without a trailing newline the rest of the line is dropped | a parse error | jq reads input as C strings |
| `fromjson` error text for a string with a NUL | the quoted input stops at the NUL (`"\u0000" \| fromjson` says `while parsing ''`) | shows the whole string (`while parsing '\u0000'`) | jq prints the message from a C string |
| Uncaught error message with a NUL | printed up to the NUL (`error("a\u0000b")` prints `jq: error (at <unknown>): a`) | printed whole, NUL included; `try ... catch .` gives the full string in both | jq prints the message from a C string |
| `strftime`/`mktime` on times far outside the 32-bit year range (`[1e1000,1e1000] \| strftime(...)`) | wraps around to a nonsense date (`-2147481749--2147483648-00...`) | the error `invalid gmtime representation` | jq converts to `int` without a range check |

## On Windows

| Area | jq 1.8.1 (`jq.exe`) | rjq | Why |
|---|---|---|---|
| Line endings | writes `\r\n` unless given `-b` | always writes `\n`, as with `-b`; input is read as bytes | Output is the same on every platform; `-b` is accepted and does nothing |
| Color by default | turns on the console's VT mode and colors | colors only in terminals that already handle VT codes (Windows Terminal, VS Code, ConEmu, ANSICON, mintty); `-C` forces it | Turning on VT mode needs a Win32 call, and rjq has no `unsafe` |
| Local time zone (`localtime`, `mktime`, `strflocaltime`, `%Z`) | the zone Windows is set to | UTC, unless `TZ` holds a POSIX rule such as `EST5EDT,M3.2.0,M11.1.0` or `TZDIR` points to a zoneinfo directory | rjq reads time zones from tzdata files, which Windows doesn't have |

## Extensions over jq

rjq has jaq's format and file options, which jq 1.8.1 lacks: `--from FORMAT`, `--to FORMAT` (`raw`, `raw0`, `json`, `cbor`, `yaml`, `toml`, `xml`, `csv`, `tsv`), `--raw-input0`, `-i`/`--in-place` and `-o`/`--output FILE`. Without them rjq behaves exactly as jq. `--stream`, `--seq` and `--strict` apply to JSON input only.

rjq also has the builtins jaq 3.2 has and jq 1.8.1 lacks: `fromyaml`, `toyaml`, `fromtoml`, `totoml`, `fromxml`, `toxml`, `fromcsv`, `tocsv`, `fromtsv`, `totsv`, `fromcbor`, `tocbor`, `tobytes`, `isarray`, `isboolean`, `isnumber`, `isobject`, `isstring`, `escape_html`, `unescape_html`, `escape_sh`, `encode_uri`, `decode_uri`, `encode_base64`, `decode_base64`, `pow10`, `ilogb`, `key_values`, `path_value(f)`, `totype(p; e)`, `min_by_or_empty(f)`, `max_by_or_empty(f)`, `debug_empty`, `stderr_empty`, `error_empty`, `halt($code)`, `repl`, and jaq's regex helpers `matches`, `split_`, `split_matches`, `scan_` and `capture_of_match`. jq rejects these names as undefined, so no program jq runs can tell. `builtins` still lists only jq's names, and a definition of your own with one of these names wins.

Like jaq, rjq has byte strings, made by `tobytes`, `tocbor`, CBOR byte strings and YAML `!!binary`. A byte string has type `"string"`, equals and sorts with the text string of the same bytes, and has its byte count as `length`; `.[i]` is a byte, `.[i:j]` a byte string, `+` joins two, and `startswith`, `endswith`, `ltrimstr` and `rtrimstr` compare bytes. JSON has no byte strings, so JSON output, `tojson` and `tostring` give the text the bytes decode to, with bad UTF-8 replaced by U+FFFD as jq does for input. `-r`, `-j` and `--raw-output0` write the raw bytes, so `rjq -nj '... | tocbor'` writes binary CBOR. `--to cbor` writes a CBOR byte string and `--to yaml` writes `!!binary`. A program that never makes one sees no change.

## Differences from jaq 3.2

The options above follow jaq 3.2 except in these places.

| Area | jaq 3.2 | rjq | Why |
|---|---|---|---|
| Number output | its own forms: `Infinity`, `NaN`, `1.0`, `+1.5` and `007.5` from CSV | jq 1.8.1's: `1.7976931348623157e+308`, `null`, `1`, `1.5`, `7.5` | One number printer, jq's; jaq's forms aren't always JSON |
| CBOR byte strings | byte strings, printed as `b"\x01\xff"` | byte strings, printed in JSON as their text with bad UTF-8 replaced by U+FFFD; `-r` writes the bytes | `b"..."` isn't JSON |
| CBOR map keys that aren't text | kept as values (`{1:2}`) | the key's JSON text (`{"1":2}`) | jq objects have string keys only |
| CBOR tags other than 2 and 3 (bignums) | `unsupported tag: N` | the tagged item, tag ignored | RFC 8949 lets decoders skip unknown tags; self-described CBOR (tag 55799) then reads |
| CBOR `undefined` | `unsupported simple value: 23` | `null` | RFC 8949 section 6.1 maps it to null for JSON |
| Writing computed whole numbers as CBOR | `1.5*2` is the float 3.0 | the integer 3 | rjq doesn't track whether a computed number came from a float; a number that prints without a point or exponent is an integer |
| Writing `-0` and NaN as CBOR | `-0` from JSON is the integer 0; NaN is `f9 fe00` | the float -0.0; NaN is `f9 7e00` | rjq keeps the sign of zero; `7e00` is RFC 8949's preferred NaN |
| CSV and TSV fields with bad UTF-8 | kept as raw bytes | replaced by U+FFFD | As `-R` does in jq |
| `-R` and `--from raw` on CRLF lines | strips `\r\n` | strips only `\n` | jq's `-R` |
| `--raw-input0` on an empty file | one empty string (none on empty stdin) | no input from either | Same as empty stdin and as `-R` |
| `-s` with several files | one array per file, and `-n` runs once per file | one array for all files, one run | jq's `-s` and `-n` |
| `-s` with `--from toml` | ignored | an array of the files' tables | `-s` always gives an array, as in jq |
| Input format picked from a file's extension | always, so `jaq . x.yaml` reads YAML | only with `-i` | Without the new flags rjq reads JSON, as jq |
| Output format of `-i` | JSON unless `--to`, so a TOML file becomes JSON | the file's own format unless `--to`, `-r` or `-j` | Rewriting a file in place shouldn't change its format |
| A runtime error, or a CSV/TSV row that isn't an array of scalars | `Error: ...`, exit 2 or 5, stops | `jq: error (at file:line): ...`, exit 5, goes on with the next input | jq's handling of runtime errors; `-o` and `-i` still leave their file alone after any error |
| Input parse errors | `Error: failed to parse: msg` | `jq: parse error: msg`, with jaq's message for CBOR | rjq's error prefix, as for JSON |
| Errors for missing files and bad options | `Error: x: No such file or directory (os error 2)` | `jq: error: Could not open x: No such file or directory` | jq's wording |
| Mode of a new `-o` file | 0600 | 0666 minus the umask, or the old file's mode | As a shell redirect; jaq's comes from its temp file |
| Colored output | YAML is colored too | only JSON is colored | The format writers have no color support yet |
| TOML dates and times (`d = 1979-05-27T07:32:00Z`, `t = 07:32`) | fails with `invalid number` | reads each as a string with its source text | TOML 1.0 requires them; a string keeps the exact text, and `--to toml` writes it back quoted |
| TOML `+0x1F`, `+0o7`, `+0b1` | reads them | `invalid number` | TOML allows a sign only on decimal numbers |
| TOML DEL (U+007F) in a comment | accepted | `unexpected character found` | TOML forbids control characters in comments |
| TOML floats in JSON output | `1e300`, `5e22`, `Infinity`, `NaN` | `1e+300`, `5e+22`, `1.7976931348623157e+308`, `null` | rjq prints numbers as jq does; floats without an exponent keep jaq's text (`1.0`, `1000.0`) |
| Numbers in `--to toml` / `--to xml` | jaq's number text (`1e3` stays `1e3`) | jq's number text (`1E+3`); infinities and NaN still write as `inf`, `-inf`, `nan` in TOML | Same printer as rjq's JSON output |
| `--to toml` with an empty key (`{"": 1}`) | writes ` = 1` and `[]`, which isn't valid TOML | writes `"" = 1` and `[""]` | jaq writes empty keys bare |
| XML mismatched or unclosed tag errors | position `(at 1:1)` for any tag without a prefix | the tag's real line and column | jaq takes the position of the empty prefix |
| XML elements nested deeper than 10000 | crashes with a stack overflow (from about 10000 levels) | `elements nest deeper than 10000` | The same limit as jq's JSON parser |
| `--to xml` of `{"xmldecl": {"standalone": true}}`, as `--from xml` reads `standalone="yes"` | fails: `invalid entry in attribute object` | writes `standalone="yes"` (`"no"` for false) | jaq can't write back what it reads |
| `--to xml` attribute values containing `"` | writes `x="say "hi""`, which isn't well-formed | writes `x='say "hi"'` when the value has no `'` | Values are raw text, so only the quote can change |
| `--to xml` error messages | `invalid entry in tac object: {""x"": 1}` | `invalid entry in tac object: {"x": 1}` | jaq quotes the key twice |
| YAML: mapping keys that are null, booleans or numbers | kept as non-string keys, printed as non-JSON (`1: a` gives `{1:"a"}`) | the key's JSON text (`{"1":"a"}`; an empty key gives `"null"`) | rjq objects, like jq's, have only string keys |
| YAML: mapping keys that are sequences or mappings | printed as non-JSON (`? [a]` gives `{["a"]:null}`) | an error: `object keys must be strings, not an array (1:2)` | No string form is safe: through aliases a key's text can grow exponentially |
| YAML: `!!binary` | a byte string, printed as `b"hello"` | a byte string, printed in JSON as its text with bad UTF-8 replaced by U+FFFD; `--to yaml` writes it back as `!!binary` | `b"..."` isn't JSON |
| YAML: `.inf`, `-.inf`, `.nan` read and printed as JSON | `Infinity`, `-Infinity`, `NaN`, which aren't JSON | as jq prints infinities and NaN (`1.7976931348623157e+308`, `null`) | JSON output stays JSON; `--to yaml` still writes `.inf` and `.nan` as jaq does |
| YAML: number text | jaq's (`1e5`, `1e+100`) | jq 1.8.1's, as rjq prints JSON (`1E+5`, `1E+100`) | Same numbers, as in rjq's JSON output |
| YAML: `---` after a top-level block scalar (`--- \|` then `foo`, `---`, `bar`) | reads `---` and the lines after it into the scalar (`"foo\n---\nbar\n"`) | `---` starts the next document (`"foo\n"`, then `"bar"`) | The YAML spec ends a document at `---`; saphyr-parser misses it here |
| YAML: byte order mark at the start of the input | kept as part of the first key or scalar (`"\ufeffa"`) | skipped | YAML allows a BOM before the stream |
| YAML: block collections nested thousands of levels deep | crashes with a stack overflow | reads them | rjq builds values without recursion |
| YAML: `-S` with `--to yaml` | sorts keys only in compact (flow) output | sorts keys in every layout | `-S` asks for sorted keys |
| YAML: a broken flow collection that spans lines and holds over 1024 tokens | reports the first scanner error inside it | may report an earlier structure error inside it instead | rjq hands such a collection to the parser as it scans it rather than holding every token (jaq takes 1.5 GB for a 25 MB flow document) |
| Byte strings in JSON output, `tojson` and `@json` | `b"ab"` | `"ab"`: the text the bytes decode to, bad UTF-8 as U+FFFD | JSON output stays JSON |
| `b"..."` in JSON text | read as a byte string, so `tobytes \| tojson \| fromjson` gives the bytes back | a parse error, as in jq | rjq reads JSON as jq does |
| Byte strings as object keys (`{("a" \| tobytes): 1}`, CBOR byte-string keys, YAML `!!binary` keys) | kept as byte-string keys (`{b"a":1}`) | the key's text (`{"a":1}`) | Objects have string keys only, as in jq |
| jq's builtins given a byte string (`explode`, `test`, `ascii_downcase`, `.[]`, `keys`, `split`) | `cannot use b"ab" as string` and the like | jq's error for that builtin (`explode input must be a string`) | jq's builtins keep jq's messages |
| Other jq builtins on byte strings | `@sh`, `@csv` and `@base64d` reject them; `contains` compares them whole; `.[1.7]` and `has(1.5)` fail; `has(-1)` counts from the end; `reverse` fails | jq's formats, `contains` and `inside` use the text; `.[1.7]`, `has` and `reverse` treat the bytes as an array of numbers, as jq treats arrays | The closest jq meaning |
| Repeating a byte string 0 times (`. * 0`) | `null` | an empty byte string | jq 1.8.1 gives `""` for `"ab" * 0` |
| `toxml` of a byte string | writes `b"ab"` | writes its text | `b"..."` means nothing in XML |
| Values shown in format errors (`cannot serialise {"a":b"ab"} as TOML: ...`) | byte strings inside the value as `b"ab"` | as JSON text (`{"a":"ab"}`); a byte string on its own still shows as `b"ab"` | rjq's JSON printer shows the value |
| `decode_uri` and `decode_base64` results that aren't UTF-8 | written out as raw bytes, so the output isn't UTF-8 | bad UTF-8 replaced by U+FFFD | As jq does with every string it builds |
| Errors from jq builtins that jaq's are built on (`1 \| key_values`, `1 \| path_value(1)`, `"x" \| totype(isnumber; error)`) | jaq's wording (`cannot use 1 as iterable (array or object)`) | jq's wording (`number (1) has no keys`) | rjq builds them on jq's `keys`, `path` and `fromjson` |
| `path_value` on a slice | the path holds `{"start":1}` | `{"start":1,"end":null}` | `path` gives slices this way in jq |
| `@csv` and `@tsv` | jaq's `tocsv` and `totsv` | jq's | jq's formats |
| `repl` | line editing and a history file, read from the terminal | plain lines from `/dev/tty`, or stdin when there is none; no history | rjq uses only the standard library |
