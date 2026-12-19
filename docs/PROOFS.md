# What is proved about rjq

rjq's release binary is built by [Rattle](https://github.com/anthropics/rattle), a verified compiler for a Rust-like language. This page lists what that build proves, what it assumes, and how that compares with jq 1.8.1 and jaq.

## Every run of the binary

Rattle checks, with machine-checked proofs, that every run of `rjq` has no undefined behavior, for any input. The theorem is about the x86-64 code in the shipped executable, not just the source: Rattle's backend is proved to compile faithfully, down to a model of x86-64 and Linux. The build lists no axioms and links no foreign code (`bazel-bin/rjq_cli.verdict` has no `.axioms` file).

So these can't happen in rjq, on any input:

- a buffer overflow, an out-of-bounds read or write, a use after free, or a double free;
- signed overflow or a pointer bug that the C standard leaves undefined (rjq's arithmetic is checked, and a failed check stops the process cleanly);
- a data race.

## Functional contracts

Some kernels go further. Each is a crate under `proved/` in plain Rattle, with `#![total]`, so it is proved never to panic and always to return. Each has an `ensures` contract that says what it returns, in terms of a short reference spec in its `specs/`. rjq calls these kernels; it doesn't keep its own copies of them.

| Kernel | Contract | Spec |
|---|---|---|
| `implode` codepoints | `result ≡ specs.implode_char cp`: a Unicode scalar value is kept, anything else becomes U+FFFD | [`proved/codepoint`](../proved/codepoint/specs/Lib.antt) |
| `@base32` / `@base32d` | `encode` and `decode` match an RFC 4648 §6 spec (decode stops at the first `=`, fails on any byte outside the alphabet); lemma `round_trip`: `decode (encode bytes) ≡ some bytes` | [`proved/base32`](../proved/base32/specs/Lib.antt) |
| `@base64` / `@base64d` | `encode` and `decode` match an RFC 4648 spec with jq's decode rules (stop at the first `=`, a lone last symbol fails); `decode (encode data) ≡ Ok data` for any bytes | [`proved/base64`](../proved/base64/specs/Base64.antt) |
| JSON string output | `escape` writes exactly jq's escapes (short forms, lowercase `\u00xx` for controls and DEL, `\uXXXX` and surrogate pairs under `-a`); proved `read_back`: reading the output as a JSON string gives the original text | [`proved/strings`](../proved/strings/specs/Escape.antt), [reader spec](../proved/strings/specs/Unescape.antt) |
| JSON numbers | `number_len` accepts exactly RFC 8259 numbers plus jq 1.8.1's named extras (leading zeros, `1.`, `.5`, `+`, `inf`, `nan` with only a zero payload); proved clause `cve_2024_53427`: an accepted token never holds a NaN payload like `NaN1234` | [`proved/number`](../proved/number/specs/Lib.antt), [CVE proof](../proved/number/proofs/Payload.antt) |
| Slices and indices | `.[a:b]`, `.[i]` and `setpath` follow jq's rules; slice ends always fall inside the value; a `setpath` index stops at 2^29−1, jq's fix for CVE-2024-23337 | [`proved/slice`](../proved/slice/specs/Lib.antt) |
| Invalid UTF-8 input | `result ≡ specs.lossy bytes`: one U+FFFD per bad sequence, as jq does (not Rust's rule); valid UTF-8 comes back unchanged | [`proved/utf8`](../proved/utf8/specs/Lib.antt) |
| UTF-8 check | `valid_prefix` ensures `IsLongestValid b result`: the longest prefix that is UTF-8 (no overlongs, surrogates or code points past U+10FFFF), the same count as std's `valid_up_to`. `as_text` and `into_text` give text exactly when the bytes are UTF-8; the `IsUtf8` precondition of their one `unsafe` call, `from_utf8_unchecked`, is proved from that contract | [`proved/utf8`](../proved/utf8/specs/Lib.antt), [proof](../proved/utf8/proofs/Prefix.antt) |
| `@uri` / `@urid` | `encode` and `decode` match the spec; `uri_decode (uri_encode s) ≡ some s` for any UTF-8 text | [`proved/uri`](../proved/uri/specs/Lib.antt), [round trip](../proved/uri/lemmas/RoundTrip.antt) |
| `ascii_downcase` `ascii_upcase` `startswith` `endswith` `ltrimstr` `rtrimstr` | Match jq's spec, including `rtrimstr("")` giving `""`; proved laws: case changes are idempotent and leave non-ASCII bytes alone; `prefix + ltrimstr(prefix) == text` when it starts with `prefix` | [`proved/text`](../proved/text/specs/Lib.antt), [laws](../proved/text/lemmas/Laws.antt) |
| `@html` `@sh` `@csv` `@tsv` | Output matches jq byte for byte; `@html` output has no raw `< > "`; a POSIX shell reads `@sh` output as exactly one word; `@tsv` output has no raw tab or line break | [`proved/formats`](../proved/formats/specs/Lib.antt) |

To check a contract, you only read its clause in `src/lib.rt` and the spec it names. You don't need to read the proof; AnTT checks it. `bazel build //proved/NAME:rjq_NAME` rechecks one crate in seconds.

## Compared with jq and jaq

jq lists 27 security advisories on [GitHub](https://github.com/jqlang/jq/security/advisories). They fall into these classes:

| Class | Advisories | In rjq |
|---|---|---|
| Memory corruption or undefined behavior: heap and stack buffer overflows, out-of-bounds reads, use after free, signed overflow, pointer UB, type confusion | 17 | Ruled out by the theorem above |
| Stack overflow from deep recursion | 6 | Not proved. Rattle's theorem allows a stack overflow at any call. rjq uses loops and explicit stacks for input depth, and its tests check deep input. |
| A NUL byte cutting input or a path short | 3 | Not proved. Tested, and listed in `COMPAT.md`. |
| Hash collisions slowing a lookup | 1 | Not proved. rjq uses no hash map on input keys. |

jaq is written in safe Rust and its own crates use no `unsafe`. Its default build links mimalloc, a C allocator, and crates that use `unsafe` (indexmap, hashbrown, bytes, memchr, ryu). Nothing checks rustc or LLVM, so no theorem covers jaq's executable.

## What isn't proved

- **Speed and memory.** Rattle makes no claims about time or memory use. rjq's lead over jq and jaq comes from the benchmarks in the README, not from a proof.
- **Running out of resources.** A run can still stop when it runs out of stack or heap.
- **Most of rjq's behavior.** Outside `proved/`, rjq is proved free of undefined behavior, but not to compute jq's answers. That rests on jq's own test suite, the differential tests and fuzzing.

## What is trusted

Rattle's [threat model](https://github.com/anthropics/rattle/blob/main/docs/THREAT_MODEL.md) lists it all. The main parts are:

- AnTT's proof checker;
- Rattle's front end, which turns source into the code the proofs cover;
- the models of x86-64 and Linux;
- the bootstrapped `rattle` executable.

A contract is only as good as its spec, so the specs are kept small enough to review by eye.
