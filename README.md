# rjq

jq, written in [Rattle](https://github.com/anthropics/rattle). It aims to be a drop-in replacement for jq 1.8.1: same language, same flags, same output.

**Status: in progress.** Not ready for use yet.

## Why

- **Memory safe by proof.** Rattle checks every index, every arithmetic op and every allocation, all the way down to the machine code it emits.
- **No stack overflows.** The interpreter keeps its own stacks on the heap, so deep JSON or deep recursion can't crash it.
- **Fixes jq's known bugs** where jq is clearly wrong. Each difference is listed in [COMPAT.md](COMPAT.md).

## Speed

rjq against jq 1.8.1 on `tools/bench.py`. Both print the same output on every case.
Measured on an Intel Xeon Platinum 8488C, Linux, with the stock-Rust build (`cargo build --release`);
the Rattle build isn't measured yet.

| Workload | jq | rjq | Speedup |
|---|---|---|---|
| Pretty print, 30 MB array of objects | 1.27 s | 0.53 s | 2.4x |
| Compact print, same file | 1.11 s | 0.51 s | 2.2x |
| Array of 1M numbers | 0.54 s | 0.30 s | 1.8x |
| 300k lines of JSON, identity | 1.44 s | 0.57 s | 2.5x |
| 300k lines, `.name` | 0.76 s | 0.36 s | 2.1x |
| 300k lines, `select` + object | 0.88 s | 0.50 s | 1.8x |
| `map(. * 2) \| add`, 1M numbers | 1.15 s | 0.61 s | 1.9x |
| `sort`, 1M numbers | 1.82 s | 0.66 s | 2.8x |
| `group_by`, 200k objects | 1.46 s | 0.83 s | 1.8x |
| `unique_by`, 200k objects | 1.48 s | 0.68 s | 2.2x |
| `join` of 100k strings | 5.08 s | 0.23 s | 22x |
| `@csv`, 200k rows | 1.04 s | 0.59 s | 1.8x |
| `to_entries` / `with_entries` | 0.14 s | 0.07 s | 2.0x |
| `.price \|= floor` on 200k objects | 1.50 s | 0.97 s | 1.5x |
| Regex `test`, 300k lines | 1.27 s | 0.82 s | 1.6x |
| Regex `gsub`, 300k lines | 31.9 s | 23.5 s | 1.4x |
| String ops (`ascii_upcase`, `ltrimstr`, `tonumber`) | 2.52 s | 1.94 s | 1.3x |
| `-s` slurp + reduce | 1.46 s | 1.07 s | 1.4x |
| `tojson` / `fromjson` round trip | 1.76 s | 1.34 s | 1.3x |
| `reduce range(3000000)` | 0.68 s | 0.55 s | 1.2x |
| `paths` / `walk` on a deep tree | 0.46 / 1.11 s | 0.40 / 0.93 s | 1.2x |
| `--stream` | 0.33 s | 0.27 s | 1.2x |
| Startup, 200 runs of `-n 1` | 0.51 s | 0.52 s | 1.0x |
| **All cases** | **62.6 s** | **39.5 s** | **1.6x** |

`join` is linear in rjq; jq's is quadratic (400k strings: jq 31 s, rjq 0.16 s).

Peak memory (MB), same files:

| Workload | jq | rjq |
|---|---|---|
| Pretty print | 206 | 232 |
| 300k lines of JSON | 14 | 14 |
| Array of 1M numbers | 125 | 207 |
| `-s` slurp + reduce | 485 | 320 |
| `sort` | 140 | 147 |
| `group_by` | 204 | 226 |
| Startup | 14 | 14 |

Reproduce with `tools/bench.py` (needs jq on `PATH`; data goes in `$BENCH_DIR`).

## Build

rjq needs Rattle's repository beside it:

```sh
git clone https://github.com/anthropics/rattle ../rattle
(cd ../rattle/rattle && ./bootstrap.sh)   # builds the Rattle compiler, takes hours
bazel build //:rjq
```

For quick development builds, stock Rust also compiles the same sources:

```sh
cargo build --release
```

## Test

```sh
./target/release/rjq -L tests/upstream/modules --run-tests tests/upstream/jq.test
tools/shtest.sh
tools/difftest.sh
tools/errfuzz.py 1 5000
```

`tests/upstream` is jq's own test suite, and `tools/shtest.sh` runs its shell tests. `tools/difftest.sh` runs the same programs through rjq and jq and compares the output byte for byte. `tools/errfuzz.py` mutates those programs and checks that rjq's compile errors match jq's.

Syntax errors come from jq's own grammar tables, so they read exactly as jq's do. `tools/gen_syntax_tables.py` rebuilds `src/syntax/tables.rs` from the `parser.c` in jq's source.

## License

MIT. See [NOTICE](NOTICE) for the parts that come from jq and others.
