<h1 align="center">rjq</h1>

<p align="center">A jq 1.8 replacement in Rust: same language, same flags, same output, byte for byte.</p>

<p align="center">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/github/license/AnshulDesai/rjq"></a>
  <a href="https://github.com/AnshulDesai/rjq/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/AnshulDesai/rjq"></a>
</p>

rjq runs jq programs and prints exactly what [jq](https://github.com/jqlang/jq) 1.8.1 prints, including its error messages and exit codes. It is written in the Rust dialect of [Rattle](https://github.com/anthropics/rattle), a compiler that proves programs memory safe, and the same sources also build with stock Rust.

**Status: in progress.** rjq passes jq's own test suite, but it has not been built with Rattle yet, so none of its safety properties are proven. There is no release.

```console
$ echo '[{"user":"ana","age":31},{"user":"bo","age":25},{"user":"cy","age":40}]' | rjq -c 'map(select(.age > 30) | .user)'
["ana","cy"]

$ echo '{"a":1' | rjq .
jq: parse error: Unfinished JSON term at EOF at line 2, column 0
```

## Why rjq

- **Drop-in.** Same filters, flags, output format, error text and exit codes as jq 1.8.1.
- **Fastest and smallest.** Quicker than both jq 1.8.1 and jaq on every workload in the [benchmarks](#performance), with the lowest peak memory on each: about 7x faster than jq and 4.4x faster than jaq on the whole set.
- **No stack overflows.** The interpreter keeps its own stacks on the heap, so deep JSON or deep recursion in a jq program can't crash it.
- **Linear where jq is quadratic.** `join` and repeated string appends are linear. Regexes like `(a+)+$`, which make jq fail with a retry limit, answer in linear time.
- **Fixes jq's clear bugs, and lists them.** Every difference from jq is in [COMPAT.md](COMPAT.md) with its reason.
- **Built for proof.** The code keeps to the subset of Rust that Rattle accepts: `std` only, no `unsafe`, errors as values instead of panics. The goal is a release binary from Rattle, which checks every index, arithmetic op and allocation down to the machine code it emits.

## Install

There are no prebuilt binaries or packages yet. Build from source with Rust 1.85 or newer (the crate uses edition 2024):

```sh
git clone https://github.com/AnshulDesai/rjq
cd rjq
cargo build --release
./target/release/rjq --version   # jq-1.8.1
```

The binary is `target/release/rjq`. Copy it onto your `PATH`, or name it `jq` to use it in place of jq.

### Building with Rattle

The intended release build uses Rattle through Bazel. rjq expects Rattle's repository beside it:

```sh
git clone https://github.com/anthropics/rattle ../rattle
(cd ../rattle/rattle && ./bootstrap.sh)   # builds the Rattle compiler, takes hours
bazel build //:rjq
```

[`BUILD.bazel`](BUILD.bazel) and [`MODULE.bazel`](MODULE.bazel) hold the setup. This build has not succeeded yet.

## Usage

rjq takes the same arguments as jq. `rjq --help` lists them.

```console
$ echo '[3,1,2]' | rjq -c 'sort, length, (map(. * 10) | add)'
[1,2,3]
3
60

$ echo '[{"user":"ana","age":31},{"user":"bo","age":25}]' | rjq -r '.[] | "\(.user)\t\(.age)"'
ana	31
bo	25

$ rjq -n --arg name world '"hello \($name)"'
"hello world"

$ printf '{"a":1}\n{"a":2}\n{"a":3}\n' | rjq -s 'map(.a) | add'
6

$ rjq -n '1 +'
jq: error: syntax error, unexpected end of file at <top-level>, line 1, column 3:
    1 +
      ^
jq: 1 compile error
```

Errors start with `jq:` on purpose, so tools that parse jq's errors keep working.

## Performance

Time and peak memory against jq 1.8.1 (C) and [jaq](https://github.com/01mf02/jaq) 3.2 (Rust). Lower is better; the best in each row is in bold.

| Workload | jq | jaq | rjq | jq MB | jaq MB | rjq MB |
|---|--:|--:|--:|--:|--:|--:|
| Pretty print, 35 MB array of 200k objects | 1.255 s | 0.518 s | **0.269 s** | 206 | 280 | **134** |
| Compact print, same file | 1.099 s | 0.452 s | **0.270 s** | 206 | 280 | **135** |
| Array of 1M numbers | 0.520 s | 0.165 s | **0.152 s** | 125 | 119 | **37** |
| 300k lines of JSON, identity | 1.408 s | 1.232 s\* | **0.420 s** | 9 | 51\* | **7** |
| 300k lines, `.name` | 0.764 s | 0.895 s | **0.301 s** | 9 | 53 | **7** |
| 300k lines, `select` + object | 0.839 s | 0.895 s | **0.419 s** | 9 | 53 | **7** |
| `map(. * 2) \| add`, 1M numbers | 1.137 s | 0.535 s | **0.294 s** | 112 | 155 | **52** |
| `sort`, 1M numbers | 1.804 s | 1.519 s | **0.319 s** | 140 | 128 | **83** |
| `group_by`, 200k objects | 1.459 s | 0.635 s | **0.422 s** | 204 | 324 | **170** |
| `-s` slurp + reduce, 300k lines | 1.479 s | 0.706 s | **0.481 s** | 485 | 599 | **249** |
| `map(tostring) \| join`, 100k numbers | 5.075 s | 0.186 s | **0.140 s** | 92 | 121 | **52** |
| String ops (`ascii_upcase`, `ltrimstr`, `tonumber`) | 2.523 s | 1.605 s | **0.510 s** | 9 | 51 | **7** |
| Regex `test`, 300k lines | 1.275 s | 1.545 s | **0.515 s** | 9 | 52 | **7** |
| Regex `gsub`, 300k lines of text | 31.817 s | 22.401 s | **0.751 s** | 9 | 25 | **7** |
| `-R` + `split`, 300k lines of text | 0.309 s | 1.190 s | **0.206 s** | 9 | 23 | **7** |
| `reduce range(3000000)` | 0.682 s | 0.590 s | **0.498 s** | 9 | 13 | **7** |
| `[range(1000000)] \| map(. % 7) \| add` | 0.610 s | 0.442 s | **0.240 s** | 52 | 61 | **33** |
| `[paths]` on a deep tree | 0.449 s | 0.260 s | **0.128 s** | 134 | 148 | **98** |
| `walk` on a deep tree | 1.108 s | 0.826 s | **0.366 s** | 80 | 74 | **40** |
| `map(.price \|= floor)`, 200k objects | 1.484 s | 0.361 s | **0.342 s** | 264 | 286 | **183** |
| `with_entries` on a deep tree | 0.141 s | 0.079 s | **0.048 s** | 57 | 84 | **28** |
| `tojson` / `fromjson` round trip | 1.754 s | 0.630 s | **0.615 s** | 387 | 286 | **234** |
| `--stream` on a deep tree | 0.337 s | unsupported | **0.247 s** | 9 | unsupported | **7** |
| `unique_by`, 200k objects | 1.440 s | 0.450 s | **0.326 s** | 204 | 314 | **166** |
| `@csv`, 200k rows | 1.027 s | 0.851 s | **0.357 s** | 200 | 280 | **134** |
| Startup, 200 runs of `-n 1` | 0.499 s | 0.458 s | **0.247 s** | | | |
| **Total** | 62.294 s | 39.427 s | **8.885 s** | | | |

\* jaq's output differs from jq's here: it prints numbers like `6.244e-05` in a different form. jaq has no `--stream` flag; its total includes that failed 0.002 s run.

rjq is the fastest of the three on every workload, and uses the least memory on every workload. In total it is about 7x faster than jq and 4.4x faster than jaq. The closest rows are `tojson`/`fromjson`, `|=` and the plain number array, where rjq leads jaq by 2 to 8%.

Measured with `tools/bench.py --runs 5 --with jaq=...`: best time of 5 runs, peak RSS, on a 32-core x86-64 Linux machine (Intel Xeon Platinum 8488C), with rjq built by `cargo build --release`. Startup memory isn't measured. The script generates its test data in `$BENCH_DIR` and needs jq on `PATH`.

## Compatibility

rjq matches jq 1.8.1 by default and differs only where jq is clearly wrong or limited, for example printing values nested deeper than 256 levels, `@base32`, and NUL bytes in input. [COMPAT.md](COMPAT.md) lists every difference with its reason.

It is checked against jq in several ways:

- jq's own test files: `jq.test` 522 of 522 and `man.test` 231 of 231, plus `onig.test`, `manonig.test`, `base64.test`, `uri.test` and `optional.test`, all passing.
- jq's shell tests (`tests/upstream/shtest`), which cover the command-line flags.
- A differential test that runs the same programs through rjq and jq and compares output byte for byte.
- Fuzzers that generate or mutate programs and inputs and compare stdout, stderr and exit codes with jq's.

Syntax errors come from jq's own grammar tables, so they read exactly as jq's do.

## Building and testing

```sh
cargo build --release
./target/release/rjq -L tests/upstream/modules --run-tests tests/upstream/jq.test
PAGER=less ./target/release/rjq -L tests/upstream/modules --run-tests tests/upstream/man.test
tools/shtest.sh
tools/difftest.sh
tools/errfuzz.py 1 5000
```

`tests/upstream` is jq's own test suite, and `tools/shtest.sh` runs its shell tests. `tools/difftest.sh` runs the same programs through rjq and jq and compares the output byte for byte. `tools/errfuzz.py` mutates those programs and checks that rjq's compile errors match jq's; `tools/outfuzz.py` and `tools/genfuzz.py` do the same for output, on mutated and random programs and inputs. The differential tools expect jq 1.8.1 (`difftest.sh` uses `/usr/bin/jq` by default). `man.test` checks `$ENV.PAGER`, so it runs with `PAGER=less`, as in jq's own test setup.

`tools/gen_syntax_tables.py` rebuilds `src/syntax/tables.rs` from the `parser.c` in jq's source.

## Contributing

Issues and pull requests are welcome at [AnshulDesai/rjq](https://github.com/AnshulDesai/rjq). A bug report is most useful with the program, the input, and what jq 1.8.1 prints for the same.

[AGENTS.md](AGENTS.md) has the code rules: `std` only, the Rust subset that both stock Rust and Rattle accept, no recursion on input size, and no panics. Run `tools/check_comments.py` before each commit, and list any new difference from jq in [COMPAT.md](COMPAT.md).

## License

MIT. See [LICENSE](LICENSE), and [NOTICE](NOTICE) for the parts that come from jq and others.
