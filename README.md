<h1 align="center">rjq</h1>

<p align="center">A jq 1.8 replacement in Rust: same language, same flags, same output, byte for byte.</p>

<p align="center">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/github/license/AnshulDesai/rjq"></a>
  <a href="https://github.com/AnshulDesai/rjq/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/AnshulDesai/rjq"></a>
</p>

rjq runs jq programs and prints exactly what [jq](https://github.com/jqlang/jq) 1.8.1 prints, including its error messages and exit codes. It is written in the Rust dialect of [Rattle](https://github.com/anthropics/rattle), a compiler that proves programs memory safe, and the same sources also build with stock Rust.

**Status:** rjq passes jq's own test suite. From v0.2.0 the Linux x86-64 release is built with Rattle and its proofs pass, with every math builtin matching jq bit for bit.

```console
$ echo '[{"user":"ana","age":31},{"user":"bo","age":25},{"user":"cy","age":40}]' | rjq -c 'map(select(.age > 30) | .user)'
["ana","cy"]

$ echo '{"a":1' | rjq .
jq: parse error: Unfinished JSON term at EOF at line 2, column 0
```

## Why rjq

- **Drop-in.** Same filters, flags, output format, error text and exit codes as jq 1.8.1.
- **Fastest and smallest.** Quicker than both jq 1.8.1 and jaq on every workload in the [benchmarks](#performance), with the lowest peak memory on each: the Rattle release build is about 12x faster than jq and 8x faster than jaq on the whole set.
- **Speaks more than JSON.** jaq's `--from`/`--to` for YAML, TOML, XML, CSV, TSV and CBOR, plus `-i` (edit in place) and `-o FILE`, all [faster than jaq](#other-formats).
- **No stack overflows.** The interpreter keeps its own stacks on the heap, so deep JSON or deep recursion in a jq program can't crash it.
- **Linear where jq is quadratic.** `join` and repeated string appends are linear. Regexes like `(a+)+$`, which make jq fail with a retry limit, answer in linear time.
- **Fixes jq's clear bugs, and lists them.** Every difference from jq is in [COMPAT.md](COMPAT.md) with its reason.
- **Built for proof.** The code keeps to the subset of Rust that Rattle accepts: `std` only, no `unsafe`, errors as values instead of panics. The Linux x86-64 release comes from Rattle, which checks every index, arithmetic op and allocation down to the machine code it emits. Its math is ported from glibc, so it links no C code and still prints jq's digits.

## Install

Tagged releases ship prebuilt binaries for Linux (x86-64 and arm64), macOS (Intel and Apple silicon) and Windows (x86-64). On Linux and macOS, install with:

```sh
curl -sSfL https://raw.githubusercontent.com/AnshulDesai/rjq/main/tools/install.sh | sh
```

It downloads the latest release, checks it against the release's `SHA256SUMS`, and installs `rjq` to `~/.local/bin`. Add `sh -s -- --as-jq` to also link `jq` to rjq (it never replaces an existing `jq`), set `RJQ_VERSION=v0.1.0` for a specific release or `PREFIX=/usr/local` for another location, or pass `--dry-run` to see the plan.

On x86-64 Linux with an x86-64-v3 CPU (AVX2, BMI2, FMA; most CPUs since 2015) the script installs the Rattle build (`rjq-<tag>-x86_64-unknown-linux-rattle.tar.gz`). `--cargo` picks the cargo build instead. Otherwise it installs the static build (`rjq-<tag>-<arch>-unknown-linux-gnu-static.tar.gz`), which runs on any Linux, musl systems such as Alpine included, and starts faster. Like jq's own Linux releases, it links glibc statically, so math output matches glibc's. `--dynamic` installs the build linked to the system's glibc (2.28 or newer) instead.

On Windows, download `rjq-<tag>-x86_64-pc-windows-msvc.zip` from the [releases page](https://github.com/AnshulDesai/rjq/releases), check it against `SHA256SUMS`, and put `rjq.exe` on your `PATH`. It needs no runtime installed. [COMPAT.md](COMPAT.md#on-windows) lists how it differs from `jq.exe`.

To build from source, use Rust 1.85 or newer (the crate uses edition 2024):

```sh
git clone https://github.com/AnshulDesai/rjq
cd rjq
cargo build --release
./target/release/rjq --version   # jq-1.8.1
```

The binary is `target/release/rjq`. Copy it onto your `PATH`, or name it `jq` to use it in place of jq. rjq is not on crates.io; the `rjq` crate there is a different project.

### Building with Rattle

The Linux x86-64 release is built with Rattle through Bazel. rjq expects Rattle's repository beside it:

```sh
git clone https://github.com/anthropics/rattle ../rattle
(cd ../rattle/rattle && ./bootstrap.sh)   # builds the Rattle compiler, takes hours
bazel build //:rjq_cli   # the CLI; //:rjq is the library
```

[`BUILD.bazel`](BUILD.bazel) and [`MODULE.bazel`](MODULE.bazel) hold the setup. `bazel test //:unit_tests` runs the unit tests under Rattle.

### Using rjq as a Rattle library

rjq is also a library crate, `@rjq//:rjq`, for Rattle programs that need jq inside them: compile a jq program once, run it on JSON values, and get jq's exact output and error messages.

```rust
use rjq::{Options, Program, Style, Value};

let program = Program::compile(".items[] | select(.price > 10) | .name", &Options::new()).expect("valid jq");
let input = Value::parse(r#"{"items":[{"name":"a","price":12},{"name":"b","price":3}]}"#).unwrap();
for out in program.run(input) {
    println!("{}", out.unwrap().to_json(&Style::compact())); // "a"
}
```

[`docs/rattle.md`](docs/rattle.md) shows the `MODULE.bazel` and `BUILD.bazel` lines and the full API.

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

rjq also has jaq's format and file options, which jq lacks:

- `--from FORMAT` and `--to FORMAT` read and write `raw`, `raw0`, `json`, `cbor`, `yaml`, `toml`, `xml`, `csv` or `tsv`. CSV and TSV rows are arrays.
- `--raw-input0` reads NUL-separated strings, as `-R` reads lines.
- `-i`/`--in-place` replaces each input file with its output, in the file's own format. A file is left alone if its run fails.
- `-o FILE`/`--output FILE` writes the output to `FILE`, in the format its extension names.

```console
$ printf 'name,age\nana,31\n' | rjq -c --from csv .
["name","age"]
["ana",31]

$ rjq -n --to csv '["a", 1, null, true]'
"a",1,,true

$ rjq -i '.version += 1' package.json
```

It also has jaq's builtins that jq lacks: `fromyaml`/`toyaml`, `fromtoml`/`totoml`, `fromxml`/`toxml`, `fromcsv`/`tocsv`, `fromtsv`/`totsv`, `fromcbor`/`tocbor`, `tobytes`, `isarray` and the other type tests, `escape_html`, `encode_uri`, `decode_base64`, `key_values`, `path_value`, `halt($code)`, `repl` and more. Byte strings, from `tobytes`, `tocbor`, CBOR byte strings and YAML `!!binary`, have type `"string"`; JSON output shows their text and `-r` or `-j` writes their raw bytes. `builtins` still lists only jq's, and a definition of your own with the same name wins.

```console
$ rjq -n '"a: [1, 2]" | fromyaml | .a | add'
3

$ rjq -nj '{"a": 1} | tocbor' | od -An -tx1
 a1 61 61 01
```

[COMPAT.md](COMPAT.md#differences-from-jaq-32) lists where these differ from jaq 3.2.

## Performance

Time and peak memory against jq 1.8.1 (C) and [jaq](https://github.com/01mf02/jaq) 3.2 (Rust). Lower is better; the best in each row is in bold.

| Workload | jq | jaq | rjq (cargo) | rjq (Rattle) | jq MB | jaq MB | cargo MB | Rattle MB |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Pretty print, 35 MB array of 200k objects | 1.267 s | 0.522 s | 0.216 s | **0.173 s** | 206 | 280 | 102 | **100** |
| Compact print, same file | 1.103 s | 0.466 s | 0.205 s | **0.177 s** | 206 | 280 | 102 | **100** |
| Array of 1M numbers | 0.551 s | 0.167 s | 0.088 s | **0.085 s** | 125 | 119 | 37 | **36** |
| 300k lines of JSON, identity | 1.414 s | 1.226 s\* | 0.357 s | **0.337 s** | 9 | 51\* | **7** | **7** |
| 300k lines, `.name` | 0.764 s | 0.915 s | **0.225 s** | 0.238 s | 9 | 53 | **7** | **7** |
| 300k lines, `select` + object | 0.851 s | 0.931 s | 0.299 s | **0.293 s** | 9 | 53 | **7** | **7** |
| `map(. * 2) \| add`, 1M numbers | 1.179 s | 0.539 s | 0.183 s | **0.155 s** | 112 | 155 | 52 | **51** |
| `sort`, 1M numbers | 2.049 s | 1.690 s | 0.289 s | **0.281 s** | 140 | 127 | **82** | 89 |
| `group_by`, 200k objects | 1.562 s | 0.670 s | 0.337 s | **0.237 s** | 204 | 324 | 137 | **135** |
| `-s` slurp + reduce, 300k lines | 1.539 s | 0.711 s | 0.325 s | **0.227 s** | 485 | 599 | 146 | **144** |
| `map(tostring) \| join`, 100k numbers | 5.043 s | 0.194 s | 0.088 s | **0.067 s** | 92 | 121 | **52** | 55 |
| String ops (`ascii_upcase`, `ltrimstr`, `tonumber`) | 2.508 s | 1.621 s | 0.348 s | **0.339 s** | 9 | 51 | **7** | **7** |
| Regex `test`, 300k lines | 1.273 s | 1.590 s | 0.409 s | **0.356 s** | 9 | 52 | **7** | **7** |
| Regex `gsub`, 300k lines of text | 31.737 s | 23.523 s | 0.632 s | **0.522 s** | 9 | 23 | **7** | **7** |
| `-R` + `split`, 300k lines of text | 0.309 s | 1.177 s | 0.142 s | **0.099 s** | 9 | 23 | **7** | **7** |
| `reduce range(3000000)` | 0.677 s | 0.590 s | 0.232 s | **0.169 s** | 9 | 13 | **7** | **7** |
| `[range(1000000)] \| map(. % 7) \| add` | 0.613 s | 0.447 s | 0.174 s | **0.139 s** | 52 | 61 | 33 | **32** |
| `[paths]` on a deep tree | 0.478 s | 0.267 s | 0.141 s | **0.066 s** | 134 | 148 | 94 | **89** |
| `walk` on a deep tree | 1.134 s | 0.829 s | 0.201 s | **0.155 s** | 80 | 74 | **21** | **21** |
| `map(.price \|= floor)`, 200k objects | 1.497 s | 0.364 s | 0.248 s | **0.175 s** | 264 | 286 | **105** | **105** |
| `with_entries` on a deep tree | 0.156 s | 0.082 s | 0.045 s | **0.032 s** | 57 | 84 | **24** | **24** |
| `tojson` / `fromjson` round trip | 1.787 s | 0.618 s | 0.385 s | **0.304 s** | 387 | 286 | 105 | **104** |
| `--stream` on a deep tree | 0.330 s | unsupported | 0.198 s | **0.159 s** | 9 | unsupported | **7** | **7** |
| `unique_by`, 200k objects | 1.585 s | 0.464 s | 0.254 s | **0.192 s** | 204 | 314 | 134 | **130** |
| `@csv`, 200k rows | 1.037 s | 0.850 s | 0.278 s | **0.216 s** | 200 | 280 | 102 | **101** |
| Startup, 200 runs of `-n 1` | 0.520 s | 0.521 s | 0.245 s | **0.119 s** |  |  |  |  |
| **Total** | 62.962 s | 40.977 s | 6.544 s | **5.312 s** | | | | |

\* jaq's output differs from jq's here: it prints numbers like `6.244e-05` in a different form. jaq has no `--stream` flag; its total includes that failed 0.002 s run.

Both rjq builds beat jq and jaq on every workload, in time and in peak memory. The Rattle build (the Linux x86-64 release) is the fastest on 25 of 26 rows, and in total is about 12x faster than jq and 8x faster than jaq; the cargo build is about 10x and 6x. The closest row against jaq is `update |=`, where the cargo build takes 32% less time and the Rattle build 52% less.

Measured with `tools/bench.py <rattle rjq> --runs 3 --with cargo=... --with jaq=...`: best time of 3 runs, peak RSS, on a 32-core x86-64 Linux machine (Intel Xeon Platinum 8488C). "rjq (cargo)" is `cargo build --release`; "rjq (Rattle)" is the v0.2.0 release binary. Startup memory isn't measured. The script generates its test data in `$BENCH_DIR` and needs jq on `PATH`.

### Other formats

jq can't read or write these, so the comparison is with jaq only. Best of 3 runs, same machine.

| Workload | jaq | rjq | jaq MB | rjq MB |
|---|---|---|---|---|
| `--from yaml`, 26 MB of block mappings | 1.116 s | **0.602 s** | 582 | **102** |
| `--from yaml`, one 25 MB flow document | 1.360 s | **0.635 s** | 1564 | **101** |
| `--from yaml`, 60k documents | 1.271 s | **0.649 s** | 36 | **27** |
| `--to yaml`, 25 MB of JSON | 0.514 s | **0.269 s** | 279 | **152** |
| `--from toml`, 31 MB | 2.110 s | **0.873 s** | 680 | **324** |
| `--to toml` | 0.705 s | **0.334 s** | 662 | **213** |
| `--from xml`, 57 MB | 3.292 s | **1.100 s** | 1487 | **556** |
| `--to xml` | 1.844 s | **1.177 s** | 2339 | **684** |
| `--from csv`, 32 MB | 0.849 s | **0.331 s** | 43 | **34** |
| `--from tsv`, 32 MB | 0.594 s | **0.185 s** | 43 | **34** |
| `--to csv` | 0.381 s | **0.217 s** | 484 | **154** |
| `--from cbor`, 24 MB | 1.476 s | **0.597 s** | 33 | **26** |
| `--to cbor`, 25 MB of JSON | 0.301 s | **0.198 s** | 279 | **120** |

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
