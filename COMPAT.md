# Differences from jq 1.8.1

rjq matches jq 1.8.1 by default. It differs only where jq is clearly wrong or limited.

| Area | jq 1.8.1 | rjq | Why |
|---|---|---|---|
| Invalid JSON numbers in input (`01`, `1.`, `.5`) | accepted | parse error | Not JSON ([jq#2414](https://github.com/jqlang/jq/issues/2414)) |
| `nan` and `NaN` in JSON input | read as `null` | parse error | Not JSON ([jq#1389](https://github.com/jqlang/jq/issues/1389)) |
| Printing values nested deeper than 256 | prints `<skipped: too deep>` | prints the value | jq's printer recurses; rjq's doesn't |
| Deep recursion in jq programs | can crash with a stack overflow | bounded only by memory | rjq's interpreter keeps its stacks on the heap |
| `@base32`, `@base32d` | not available | available | jq 1.7 had them |
| Regexes that backtrack exponentially, like `(a+)+$` | fails with `retry-limit-in-match over` | answers in linear time | rjq memoizes the backtracker for patterns without backreferences or lookaround |
| Regex step limit on other patterns | Oniguruma's retry limit | a step budget that scales with input size | Large inputs no longer fail at a fixed limit |
| `"l"` (longest) regex flag | not always the longest (`"aaa"\|match("a+?";"l")` gives length 2) | the longest match | Oniguruma quirk |
| `lgamma`, `lgamma_r` for -28 < x < -2 | up to 3 ulp off | correctly rounded (double-double) | Closer to the exact value in every case tested |
