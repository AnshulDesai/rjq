# Changelog

## v0.3.0

- Proved kernels: implode codepoints, slices and indices, invalid UTF-8 replacement, UTF-8 checking, `@uri`/`@urid`, `@html`/`@sh`/`@csv`/`@tsv`, `ascii_downcase`/`ascii_upcase`/`startswith`/`endswith`/`ltrimstr`/`rtrimstr`, `@base64`/`@base64d`, `@base32`/`@base32d`, JSON number syntax and JSON string escaping. Each has an `ensures` contract Rattle proves, listed in [docs/PROOFS.md](docs/PROOFS.md).
- Huge JSON strings parse in linear time and beat jaq: a 200 MB string takes 0.16 s and half jaq's memory.
- Faster non-ASCII text, `@base64d` and invalid UTF-8 in both builds; the cargo build is about 2x faster on non-ASCII input.
- `-R`, `-R -s` and `input` under `-R` decode bad UTF-8 per 4095-byte line chunk, as jq does, so a cut-off character at a line end now swallows the newline as in jq.

## v0.2.0

- Linux x86-64: a build from Rattle, `rjq-v0.2.0-x86_64-unknown-linux-rattle.tar.gz`, with its proofs passing. It needs an x86-64-v3 CPU (AVX2, BMI2, FMA). `tools/install.sh` picks it by default there; `--cargo` picks the static cargo build.
- Math: step-for-step ports of glibc 2.34's sin, cos, tan, sincos, asin, acos, atan, atan2, exp, exp2, log, log2, log10, pow, expm1, log1p, hypot, sinh, cosh, tanh, asinh, acosh and atanh. They mirror which operations glibc's x86-64 build fuses. Every math builtin now matches jq bit for bit in both the cargo and the Rattle build, with no C math library linked.

## v0.1.2

- Windows: a prebuilt `x86_64-pc-windows-msvc` zip, tested in CI against jq's test suites. It finds `~/.jq` through `%USERPROFILE%` as `jq.exe` does, accepts absolute Windows paths in `-L` and `import`, and words file errors as jq does.
- Linux: static builds that run on any distro, Alpine included. `tools/install.sh` picks them by default; `--dynamic` picks the glibc-linked build.
- Release archives include this changelog, and release notes come from it.

## v0.1.1

- `lgamma`, `gamma` and `lgamma_r` now match jq 1.8.1 bit for bit for -28 < x < -2, via a port of glibc 2.34's `lgamma_neg`. Every math builtin now matches jq.

## v0.1.0

First release.

- All of jq 1.8.1's filters, builtins and command-line options, passing jq's own test suites.
- jaq 3.2's extras: YAML, TOML, XML, CSV, TSV and CBOR input and output, byte strings, and jaq's builtins.
- Fixes for jq bugs and limits, listed in [COMPAT.md](COMPAT.md).
- Prebuilt binaries for Linux and macOS on x86_64 and arm64.
