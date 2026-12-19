# Using rjq from a Rattle program

rjq is a library as well as a CLI. The library is the Bazel target `@rjq//:rjq`, and Rust code names it as the crate `rjq`. The CLI is `//:rjq_cli` in this repo (Rattle names each crate after its target, so the two can't share a name).

## MODULE.bazel

```starlark
bazel_dep(name = "rjq")
git_override(
    module_name = "rjq",
    remote = "https://github.com/AnshulDesai/rjq",
    commit = "<a commit on master>",
)

# rjq needs Rattle, which is not in the Bazel Central Registry, so your module supplies it.
bazel_dep(name = "rattle")
local_path_override(
    module_name = "rattle",
    path = "../rattle/rattle",
)
```

rjq's own `local_path_override` of `rattle` applies only when rjq is the root module, so Bazel ignores it in your build and uses yours. Rattle's rules run the compiler at `build/rattle` inside the Rattle checkout, which `./bootstrap.sh` builds (or a release download provides). A plain `git_override` of Rattle has no `build/rattle`, so point Rattle at a checkout that has one.

## BUILD.bazel

```starlark
load("@rattle//bazel:rules.bzl", "rattle_binary")

rattle_binary(
    name = "app",
    deps = [
        "@rjq//:rjq",
        "@rattle//library/std",
    ],
)
```

## Rust

```rust
use rjq::{CompileError, Error, Options, Program, Style, Value};

fn main() {
    let mut opts = Options::new();
    opts.arg("who", "world");
    let src = r#".items[] | "hello \($who): \(.)""#;
    let prog = match Program::compile(src, &opts) {
        Ok(p) => p,
        Err(errs) => {
            eprint!("{}", CompileError::report(&errs, src));
            return;
        }
    };
    let input = match Value::parse(r#"{"items": [1, 2]}"#) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("bad input: {}", e);
            return;
        }
    };
    for result in prog.run(input) {
        match result {
            Ok(v) => println!("{}", v.to_json(&Style::pretty(2))),
            Err(e @ Error::Raised(_)) => eprint!("{}", e.report("<unknown>")),
            Err(Error::Halt(code, _)) => std::process::exit(code),
        }
    }
}
```

[`examples/filter.rs`](../examples/filter.rs) is a complete program on the same API: `bazel build //examples:filter` here, or `cargo run --example filter -- '.a' < file.json`.

## The API

- `Program::compile(src, &Options) -> Result<Program, Vec<CompileError>>`. `Options` sets `--arg` (`arg`), `--argjson` (`argjson`, `named`), `--args`/`--jsonargs` (`positional`), `-L` (`library_path`), `$ORIGIN` (`origin`) and the `-f` program directory (`program_dir`). Like jq, the first value given for a name wins. `$ARGS` and `$JQ_BUILD_CONFIGURATION` are set as in the CLI. With no library path, `import` finds nothing; the CLI's defaults are `~/.jq`, `$ORIGIN/../lib/jq` and `$ORIGIN/../lib`.
- `Program::run(&self, input) -> Run`, an iterator of `Result<Value, Error>`. After an `Error` the input yields nothing more, as in jq. For `input` and `inputs`, make a `Run` with `Program::runner`, give it `Inputs::values(..)` or `Inputs::files(.., &InputOptions)` with `set_inputs`, then `start` it on each input that `next_input` returns. One `Run` can take many inputs in turn, as the CLI does.
- `Error::Raised(v)` is an uncaught error and `Error::Halt(code, message)` is `halt` or `halt_error`. `Error::report(position)` is exactly what jq writes to stderr; `Run::input_position` gives the position jq reports.
- `CompileError::report(&errors, src)` is exactly what jq writes for compile errors.
- `Value` builds values (`null`, `bool`, `number`, `string`, `array`, `object`), parses them (`parse`, `parse_all`, `parse_all_bytes`) and inspects them (`kind`, `as_str`, `as_f64`, `get`, `index`, `elements`, `entries`). `==` is jq's equality. Numbers keep their source literal as jq 1.8 does, so `1.000` prints as `1.000`.
- `Value::to_json(&Style)` and `Value::write_json` print exactly as jq does. `Style::compact()`, `Style::pretty(indent)` and `Style::tabs()` match `-c`, `--indent N` and `--tab`; `sort_keys`, `ascii` and `colors` match `-S`, `-a` and `-C` (`Colors::jq_default`, or `Colors::parse` for a `JQ_COLORS` spec).

`debug` and `stderr` write to the process's stderr, as in jq. Parsing, compiling and printing recurse once per nesting level, so run deep input on a thread with a big stack; the CLI uses 1 GiB.

## Not yet checked

The Rattle compiler is not bootstrapped where this was written, so no Bazel build of these targets has run. Cargo builds and tests the same files.
