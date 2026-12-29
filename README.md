# cargo-underive

Find derives that nothing uses, and remove them.

The compiler warns about a function that is never called, but not about a trait implementation that is never used. A `#[derive(Hash)]` that was needed once stays after the code that needed it is gone. Those leftover derives cost compile time, and they get in the way: a new field cannot be added to a type that derives `Hash` unless the field's type is `Hash` too, even when nothing hashes the type any more.

`cargo underive` reports the derives a workspace can do without.

```text
$ cargo underive
checking the workspace as it is
214 candidate derives in 41 files
round 1: 214 derives removed, 380 errors, 150 derives put back
round 2: 64 derives removed, 31 errors, 27 derives put back
round 3: 37 derives removed, compiles
src/model.rs:12  Order     Hash, PartialOrd, Ord
src/model.rs:40  Status    Serialize
src/config.rs:8  Settings  Clone

37 of 214 derives can be removed
run `cargo underive --fix` to remove them
```

## Install

```text
cargo install cargo-underive --locked
```

It needs Rust 1.89 or later to build, and `git` on the path to run.

## Usage

```text
cargo underive                  report the unused derives
cargo underive --fix            remove them from the source files
cargo underive --allow-dirty    run with uncommitted changes, or outside git
cargo underive --manifest-path <PATH>
cargo underive --features <LIST>        also compile with these features
cargo underive --no-default-features    also compile without the default features
cargo underive --target <TRIPLE>        also compile for this platform
cargo underive --json           print the result as JSON
cargo underive --quiet          print only the result
cargo underive --verbose        also print the compiler errors it could not read
```

The exit code is 0 when nothing is unused or `--fix` removed it, 1 when unused derives were reported, and 2 on an error.

## How it works

It removes every candidate derive, runs `cargo check --workspace --all-targets`, and puts back the derives the compiler's errors ask for. It repeats that until the workspace compiles. What is still removed is unused. A set of derives is reported only after a compile without exactly that set has succeeded, so a derive that is used is never reported.

`cargo check` does not compile doc tests, so they are compiled as well when a removed derive is one they can use: a derive on a `pub` type of a library. They are compiled and not run. That builds the libraries once, which a workspace without such types does not pay for.

The source files are edited in place while it runs. Without `--fix` they are put back at the end, also after an error, Ctrl-C, or a signal that asks the process to end (SIGTERM, SIGHUP). Because of that it asks for a clean git working tree, like `cargo fix` does. An editor or a file watcher that is open on the workspace sees the files change and change back.

## What it looks at

- The standard derives (`Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Default`) and serde's `Serialize` and `Deserialize`. Other derives are never touched.
- `#[serde(...)]` and `#[default]` are removed together with the last derive they belong to.
- In a library that can be published, only types that are not `pub`: a public type's derives may be used by other crates. In a crate with `publish = false`, and in the files that are only part of a binary, a test, an example or a benchmark, public types too.

A workspace with features is compiled twice in each round: with the default features and with all of them. A derive is unused only if both compile without it, so one that is only used behind a feature is kept. `--features` and `--no-default-features` add more compiles, for uses that only show with a certain feature off.

Code for another platform is not compiled, so a derive that only `#[cfg(windows)]` code uses is reported when you run it on Linux. If the workspace has such code, name the platforms: `cargo underive --target x86_64-pc-windows-msvc`. The target has to be installed (`rustup target add`).

It leaves alone what those compiles cannot answer for:

- code under a `#[cfg(...)]` that asks for more than `test` and features, such as `#[cfg(windows)]` or `#[cfg(not(feature = "std"))]`, and files that are not part of any target;
- a use under such a condition when it does not hold in any of the compiles;
- derives inside macros and behind `cfg_attr`;
- uses that are not checked by the compiler, such as a `Debug` output that a person reads in a log. `Debug` on a type nothing formats is reported as unused; keep it if you want it for debugging.

`--fix` also removes the imports that the removed derives leave unused, such as `use serde::Serialize;`. An import that was unused before is not touched.

Warnings that are errors (`#![deny(warnings)]`, `RUSTFLAGS="-D warnings"`) do not get in the way: while it compiles, the lints of the workspace's crates are capped at warnings.

A derive is also used when the workspace compiles without it only with a warning it does not have now, so that `--fix` does not leave new warnings behind. Those derives are listed after the result, with the warning:

```text
1 derive is kept because the compiler warns without it:
src/table.rs:5  Table  PartialEq  field `loaded` is never read
```

Here nothing compares two tables, and the derived `PartialEq` is the only code that reads `loaded`. The derive goes once the field does. Only the compiler's own lints are looked at, as the workspace has set them; clippy is not run.

## JSON

`--json` prints one object on standard output and nothing else there. The exit code is the same as without it.

```json
{
  "workspace_root": "/path/to/workspace",
  "configurations": ["default features", "all features"],
  "candidates": 214,
  "rounds": 4,
  "fixed": false,
  "imports_removed": 0,
  "unused": [
    { "file": "src/model.rs", "line": 12, "type": "Order", "trait": "Hash" }
  ],
  "kept_for_warnings": [
    { "file": "src/table.rs", "line": 5, "type": "Table", "trait": "PartialEq", "warning": "field `loaded` is never read" }
  ]
}
```

`file` is relative to `workspace_root` and uses `/` on every platform. `line` is the line of the `#[derive(...)]` attribute. `kept_for_warnings` has the derives that stay because the compiler warns without them.

The design decisions are in [`docs/adr/`](docs/adr/README.md) and the vocabulary is in [`CONTEXT.md`](CONTEXT.md). How to work on it is in [`CONTRIBUTING.md`](CONTRIBUTING.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
