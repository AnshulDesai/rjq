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
- **Faster than jq.** Quicker than jq 1.8.1 on every workload in the [benchmarks](#performance), about 1.5x on the whole set.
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
| Pretty print, 35 MB array of 200k objects | 1.263 s | 0.519 s | **0.501 s** | **206** | 280 | 232 |
| Compact print, same file | 1.105 s | **0.454 s** | 0.480 s | **206** | 280 | 224 |
| Array of 1M numbers | 0.526 s | **0.163 s** | 0.292 s | 125 | **119** | 207 |
| 300k lines of JSON, identity | 1.412 s | 1.190 s\* | **0.544 s** | 9 | 51\* | **7** |
| 300k lines, `.name` | 0.760 s | 0.886 s | **0.359 s** | 9 | 53 | **7** |
| 300k lines, `select` + object | 0.840 s | 0.893 s | **0.491 s** | 9 | 53 | **7** |
| `map(. * 2) \| add`, 1M numbers | 1.142 s | **0.540 s** | 0.610 s | **112** | 155 | 113 |
| `sort`, 1M numbers | 1.819 s | 1.493 s | **0.683 s** | 140 | **127** | 147 |
| `group_by`, 200k objects | 1.461 s | **0.641 s** | 0.835 s | **204** | 324 | 226 |
| `-s` slurp + reduce, 300k lines | 1.475 s | **0.726 s** | 1.069 s | 485 | 599 | **321** |
| `map(tostring) \| join`, 100k numbers | 5.007 s | **0.187 s** | 0.224 s | **92** | 121 | 99 |
| String ops (`ascii_upcase`, `ltrimstr`, `tonumber`) | 2.518 s | **1.615 s** | 1.962 s | 9 | 51 | **7** |
| Regex `test`, 300k lines | 1.271 s | 1.598 s | **0.823 s** | 9 | 52 | **7** |
| Regex `gsub`, 300k lines of text | 31.759 s | **23.248 s** | 24.635 s | 9 | 25 | **7** |
| `-R` + `split`, 300k lines of text | 0.309 s | 1.198 s | **0.246 s** | 9 | 23 | **7** |
| `reduce range(3000000)` | 0.681 s | 0.590 s | **0.553 s** | 9 | 13 | **7** |
| `[range(1000000)] \| map(. % 7) \| add` | 0.611 s | **0.446 s** | 0.457 s | 52 | 61 | **34** |
| `[paths]` on a deep tree | 0.456 s | **0.260 s** | 0.397 s | 134 | 148 | **133** |
| `walk` on a deep tree | 1.109 s | **0.819 s** | 0.909 s | 80 | 74 | **46** |
| `map(.price \|= floor)`, 200k objects | 1.500 s | **0.361 s** | 0.965 s | 264 | 286 | **229** |
| `with_entries` on a deep tree | 0.143 s | 0.081 s | **0.075 s** | 57 | 84 | **34** |
| `tojson` / `fromjson` round trip | 1.759 s | **0.619 s** | 1.334 s | 387 | **286** | 416 |
| `--stream` on a deep tree | 0.330 s | unsupported | **0.267 s** | 9 | unsupported | **7** |
| `unique_by`, 200k objects | 1.444 s | **0.472 s** | 0.675 s | **204** | 314 | 226 |
| `@csv`, 200k rows | 1.052 s | 0.870 s | **0.592 s** | 199 | 280 | **180** |
| Startup, 200 runs of `-n 1` | 0.518 s | **0.475 s** | 0.498 s | | | |
| **Total** | 62.270 s | **40.348 s** | 40.477 s | | | |

\* jaq's output differs from jq's here: it prints numbers like `6.244e-05` in a different form. jaq has no `--stream` flag; its total includes that failed 0.002 s run.

rjq is faster than jq on every workload and about 1.5x faster in total. Against jaq it is roughly tied in total: rjq wins 11 rows and jaq wins 15, and jaq is well ahead on some whole-array work such as `|=`, `tojson` and plain number arrays. Speed work is ongoing.

On memory, rjq uses the least of the three on streaming and line-by-line workloads. On some workloads that load a whole array, such as the 1M-number array, it uses more than jq.

Measured with `tools/bench.py --runs 3 --with jaq=...`: best time of 3 runs, peak RSS, on a 32-core x86-64 Linux machine (Intel Xeon Platinum 8488C), with rjq built by `cargo build --release`. Startup memory isn't measured. The script generates its test data in `$BENCH_DIR` and needs jq on `PATH`.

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
