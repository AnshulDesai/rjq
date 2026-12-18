# rjq

jq, written in [Rattle](https://github.com/anthropics/rattle). It aims to be a drop-in replacement for jq 1.8.1: same language, same flags, same output.

**Status: in progress.** Not ready for use yet.

## Why

- **Memory safe by proof.** Rattle checks every index, every arithmetic op and every allocation, all the way down to the machine code it emits.
- **No stack overflows.** The interpreter keeps its own stacks on the heap, so deep JSON or deep recursion can't crash it.
- **Fixes jq's known bugs** where jq is clearly wrong. Each difference is listed in [COMPAT.md](COMPAT.md).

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
