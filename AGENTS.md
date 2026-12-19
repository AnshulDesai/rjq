# Working on rjq

rjq is jq written in Rattle. Each `.rs` file is in Rattle's Rust dialect, which Rattle proves memory safe with no annotations. Cargo builds the same files with stock Rust for fast tests. The release binary comes from Bazel.

## Code

- Use only `std`. No crates.
- Keep to the subset that both compilers accept: structs, enums, `match`, `for` and `while` loops, `Vec`, `Box`, `Rc`, `String`. Avoid trait objects, `impl Trait` returns, long iterator chains, `unsafe` and `HashMap` (its seed is fixed in Rattle, so hostile keys go quadratic).
- Deep input must not overflow the stack. Prefer loops and explicit stacks to recursion on input size.
- Errors are values. Never panic on any input.

## Proved kernels

- `proved/NAME/` is a crate in plain Rattle, with contracts in `src/lib.rt`, their vocabulary in `specs/` and their proofs in `proofs/`. `bazel build //proved/NAME:rjq_NAME` checks it in seconds.
- Cargo builds `gen/lib.rs`, which `tools/strip_contracts.py` writes from `src/lib.rt`. Never edit it; rerun the tool.

## Comments

- Write a comment only when a senior engineer couldn't get the intent from the code: a reason, a jq quirk, an invariant.
- One line. Never narrate what the next line does.
- Doc comments on public items say what the item means, in one sentence.
- Name jq quirks we copy, and bugs we fix, as `jq#NNNN`.
- `tools/check_comments.py` fails on comment blocks over 2 lines and on files where comments exceed 15% of lines. Run it before each commit.

## Commits

Commit and push at each checkpoint, never in between with a broken build:

1. Core compiles with cargo and `--run-tests` runs.
2. Each module (num, regex, time) lands once its differential tests pass.
3. Each jump in the pass rate of jq's own test files.
4. CLI flag parity, checked by jq's shell tests.
5. First green Rattle build (`bazel build //:rjq`).
6. Each proved component.
7. Benchmarks and a tagged release.

Before each push: `cargo build --release` succeeds, `tools/check_comments.py` is clean, and the commit message gives the test pass counts.

## Tests

- `cargo build --release && ./target/release/rjq --run-tests tests/upstream/jq.test`
- `tools/difftest.sh` compares rjq with `/usr/bin/jq` (1.8.1) on many programs.
- Every behavior that differs from jq 1.8.1 is listed in `COMPAT.md`, with its reason.
