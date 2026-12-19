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
| `lgamma`, `lgamma_r` for -28 < x < -2 | up to 3 ulp off | correctly rounded (double-double) | Closer to the exact value in every case tested |
| `@urid` on non-ASCII text | turns each byte into U+FFFD (`"é" \| @urid` gives `"��"`) | leaves text without `%` escapes as is | Only `%XX` escapes are decoded |
| `@urid` on text with a NUL character | stops at the NUL (`"a\u0000b" \| @urid` gives `"a"`) | keeps the whole string (`"a\u0000b"`) | jq decodes into a C string |
| Empty regex matches in non-ASCII text | matches inside a character's bytes (`"日本" \| [match(""; "g").offset]` gives `[0,1,1,1,2,2,2]`) | one match per character boundary (`[0,1,2]`) | Affects `match`, `gsub`, `splits` and the like with empty matches |
| Results and errors sent to the same file (`> out 2>&1`) | errors can come before earlier results, because stdout is buffered | in the order they happen | Each stream on its own is identical |
| NUL bytes in JSON input | accepted inside a number and cut there (`1\u0000.5` reads as `1`); without a trailing newline the rest of the line is dropped | a parse error | jq reads input as C strings |
