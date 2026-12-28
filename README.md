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
cargo underive --quiet          print only the result
```

The exit code is 0 when nothing is unused or `--fix` removed it, 1 when unused derives were reported, and 2 on an error.

## How it works

It removes every candidate derive, runs `cargo check --workspace --all-targets`, and puts back the derives the compiler's errors ask for. It repeats that until the workspace compiles. What is still removed is unused. A set of derives is reported only after a compile without exactly that set has succeeded, so a derive that is used is never reported.

The source files are edited in place while it runs. Without `--fix` they are put back at the end, also after an error or Ctrl-C. Because of that it asks for a clean git working tree, like `cargo fix` does. An editor or a file watcher that is open on the workspace sees the files change and change back.

## What it looks at

- The standard derives (`Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Default`) and serde's `Serialize` and `Deserialize`. Other derives are never touched.
- `#[serde(...)]` and `#[default]` are removed together with the last derive they belong to.
- In a crate that can be published, only types that are not `pub`: a public type's derives may be used by other crates. In a crate with `publish = false`, public types too.

It leaves alone what one compile cannot answer for:

- code under a `#[cfg(...)]` other than `#[cfg(test)]`, and files that are not part of any target;
- derives inside macros and behind `cfg_attr`;
- uses that are not checked by the compiler, such as a `Debug` output that a person reads in a log. `Debug` on a type nothing formats is reported as unused; keep it if you want it for debugging.

After `--fix`, an import that only a removed derive used (`use serde::Serialize;`) is left behind, and `cargo check` warns about it.

Where warnings are errors (`RUSTFLAGS="-D warnings"`, `#![deny(warnings)]`), that leftover import fails the compile, and the derives that leave one behind are kept as if they were used. Run it without denied warnings to find them.

The design decisions are in [`docs/adr/`](docs/adr/README.md) and the vocabulary is in [`CONTEXT.md`](CONTEXT.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
