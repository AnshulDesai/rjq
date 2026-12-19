# Changelog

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
