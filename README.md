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

## On real projects

What it finds in six command-line tools, at the commits named:

| Project | Derives checked | Unused | Unused, leaving out `Debug`, `Eq` and `Copy` |
|---|---:|---:|---:|
| [fd](https://github.com/sharkdp/fd) at `d5e5384` | 74 | 36 | 2 |
| [hyperfine](https://github.com/sharkdp/hyperfine) at `c516152` | 100 | 46 | 22 |
| [just](https://github.com/casey/just) at `49b3ff4` | 426 | 48 | 32 |
| [ripgrep](https://github.com/BurntSushi/ripgrep) at `496a9db` | 514 | 162 | 31 |
| [tokei](https://github.com/XAMPPRocky/tokei) at `v15.0.0` | 31 | 22 | 6 |
| [zoxide](https://github.com/ajeetdsouza/zoxide) at `v0.11.0` | 38 | 29 | 8 |

After `--fix`, the tests of each project pass. The numbers are a count and not a verdict: most of these derives are `Debug`, `Eq` and `Copy`, which are often written on purpose, and the last column is the run without them (`--skip Debug,Eq,Copy`). Measured with Rust 1.101, and ripgrep with a nightly compiler, which one of its benchmarks needs. The runs were on macOS alone: with a Windows target added, just has 47, since code for Windows uses one of the 48.

## Install

```text
cargo install cargo-underive --locked
```

Or, with [cargo-binstall](https://github.com/cargo-bins/cargo-binstall), a prebuilt binary for Linux, macOS or Windows:

```text
cargo binstall cargo-underive
```

It needs Rust 1.89 or later to build, and `git` on the path to run.

## Usage

```text
cargo underive                  report the unused derives
cargo underive --fix            remove them from the source files
cargo underive --allow-dirty    run with uncommitted changes, or outside git
cargo underive --manifest-path <PATH>
cargo underive --package <NAME>         check the derives of this package and no others
cargo underive --features <LIST>        also compile with these features
cargo underive --no-default-features    also compile without the default features
cargo underive --target <TRIPLE>        also compile for this platform
cargo underive --skip <TRAITS>          leave the derives of these traits alone
cargo underive --only <TRAITS>          check the derives of these traits and no others
cargo underive --all-traits             check every trait, whatever Cargo.toml says
cargo underive --clippy                 compile with clippy, and keep what clippy asks for
cargo underive --json           print the result as JSON
cargo underive --quiet          print only the result
cargo underive --verbose        also print the compiler errors it could not read
```

The exit code is 0 when nothing is unused or `--fix` removed it, 1 when unused derives were reported, and 2 on an error.

## Choosing what is checked

Some derives are there on purpose although nothing uses them: `Debug` for the day you need to print the value, `Eq` next to `PartialEq`. Leave those traits out, on the command line or in `Cargo.toml`:

```text
cargo underive --skip Debug,Eq,Copy
```

```toml
[workspace.metadata.underive]
skip = ["Debug", "Eq", "Copy"]
```

`only = ["Serialize", "Deserialize"]` and `--only` check those traits and no others. A package that is not in a workspace has the table as `[package.metadata.underive]`. The command line takes the place of the table, and `--all-traits` checks everything once.

A derive that stays keeps the ones it needs. With `--skip Eq`, the `PartialEq` of a type that derives `Eq` is used, since `Eq` does not compile without it.

To keep the derives of one type, write a comment on the attribute:

```rust
// underive: keep Debug
#[derive(Debug, Clone, PartialEq)]
struct Config {
    verbose: bool,
}

#[derive(Debug, Clone)] // underive: keep
struct Probe;
```

The comment is on the line above the attribute or at the end of it. With names it keeps those derives, without names every derive of the attribute. A keep comment that does nothing, such as one that names a trait the attribute does not derive, is reported as a warning.

In a large workspace, look at one package at a time with `--package` (`-p`), which can be given more than once:

```text
cargo underive -p my-parser
```

The whole workspace is still compiled, since a derive of `my-parser` may be used in another package. The result can differ a little from that of a full run. A derive that only an unused derive of another package needs is kept, which a full run would report. A full run in turn can now and then miss a derive on a type whose name is also used in another package, when an error does not show which one it means.

With the traits a workspace keeps as a rule left out and the exceptions marked, `cargo underive` exits with 0 until a derive goes out of use, which makes it a check for CI.

## How it works

It removes every candidate derive, runs `cargo check --workspace --all-targets`, and puts back the derives the compiler's errors ask for. It repeats that until the workspace compiles. What is still removed is unused. A set of derives is reported only after a compile without exactly that set has succeeded, so removing it does not break what was compiled. That is not quite the same as "nothing uses it": see [What it cannot see](#what-it-cannot-see), and run your tests after `--fix`.

`cargo check` does not compile doc tests, so they are compiled as well when a removed derive is one they can use: a derive on a `pub` type of a library. They are compiled and not run. That builds the libraries once, which a workspace without such types does not pay for.

The source files are edited in place while it runs. Without `--fix` they are put back at the end, also after an error, Ctrl-C, or a signal that asks the process to end (SIGTERM, SIGHUP). Because of that it asks for a clean git working tree, like `cargo fix` does. An editor or a file watcher that is open on the workspace sees the files change and change back.

While it runs, the original files are also in the target directory. If the process is killed and cannot put them back, the next `cargo underive` does, unless `cargo clean` came first. A file that you save during a run is not written over: the run stops, leaves the file as you saved it, and says where its content from before the run is. Derives can be missing from what you saved, if your editor had loaded the file again.

## What it looks at

- The standard derives (`Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Default`) and serde's `Serialize` and `Deserialize`. Other derives are never touched.
- `#[serde(...)]` and `#[default]` are removed together with the last derive they belong to.
- In a library that can be published, only types that are not `pub`: a public type's derives may be used by other crates. The run says how many derives that leaves out. In a crate with `publish = false` that no package outside the workspace uses, and in the files that are only part of a binary, a test, an example or a benchmark, public types too.

A workspace with features is compiled twice in each round: with the default features and with all of them. A derive is unused only if both compile without it, so one that is only used behind a feature is kept. `--features` and `--no-default-features` add more compiles, for uses that only show with a certain feature off.

Code for another platform is not compiled, so a derive that only `#[cfg(windows)]` code uses is reported when you run it on Linux. If the workspace has such code, name the platforms: `cargo underive --target x86_64-pc-windows-msvc`. The target has to be installed (`rustup target add`).

The run says when there is such code, and where:

```text
warning: 13 places are compiled for no platform that is checked, so a derive that only that code uses is reported as unused:
    src/clean.rs:146  #[cfg(windows)]
    tests/lib.rs:169  #[cfg(target_os = "linux")]
    tests/lib.rs:216  #[cfg(target_family = "windows")]
  to check that code, name a target with `--target` or as `targets` in the `underive` table of Cargo.toml;
  to leave it out on purpose, name one with `--skip-target` or as `skip-targets` there
```

Code for a platform you cannot compile for can be left out on purpose: `--skip-target x86_64-unknown-freebsd` says so, and the run no longer warns about the code that is compiled there. Nothing more is compiled, so that target need not be installed.

What a workspace needs can be written in `Cargo.toml`, so that nobody has to remember the flags:

```toml
[workspace.metadata.underive]
targets = ["x86_64-pc-windows-msvc"]
skip-targets = ["x86_64-unknown-freebsd"]
features = [["tls", "json"]]
no-default-features = true
```

Each list in `features` is one more compile, as each `--features` is. The command line adds to the table.

It leaves alone what those compiles cannot answer for:

- code under a `#[cfg(...)]` that asks for more than `test` and features, such as `#[cfg(windows)]` or `#[cfg(not(feature = "std"))]`, and files that are not part of any target;
- a use under such a condition when it does not hold in any of the compiles;
- derives inside macros and behind `cfg_attr`;
- uses that are not checked by the compiler, such as a `Debug` output that a person reads in a log. `Debug` on a type nothing formats is reported as unused; if you want it for debugging, skip the trait or mark the derive (see "Choosing what is checked").

It also leaves alone the derives whose removal can compile and mean something else, and says on which types they are:

- on a type that implements `Deref`, the traits with methods, such as `Clone`, `Ord` and `Hash`. Without the derive, `a.cmp(b)` compares what the types deref to;
- `Serialize` and `Deserialize` on a type with `#[serde(...)]` attributes, next to another derive or attribute macro. `ts-rs` and `schemars` read those attributes too.

`--fix` also removes the imports that the removed derives leave unused, such as `use serde::Serialize;`. An import that was unused before is not touched.

Warnings that are errors (`#![deny(warnings)]`, `RUSTFLAGS="-D warnings"`) do not get in the way: while it compiles, the lints of the workspace's crates are capped at warnings.

A derive is also used when the workspace compiles without it only with a warning it does not have now, so that `--fix` does not leave new warnings behind. Those derives are listed after the result, with the warning:

```text
1 derive is kept because the compiler warns without it:
src/table.rs:5  Table  PartialEq  field `loaded` is never read
```

Here nothing compares two tables, and the derived `PartialEq` is the only code that reads `loaded`. The derive goes once the field does. The lints are looked at as the workspace has set them.

That covers the compiler's own lints. If the workspace holds itself to clippy as well, run `cargo underive --clippy`, or write `clippy = true` in the `underive` table of `Cargo.toml`. The workspace is then compiled with `cargo clippy`, and a derive is also kept when clippy warns without it: `Copy` on a type that has a `to_*` method taking `self`, for one.

## What it cannot see

The compiler answers whether the code compiles, and not whether it does the same. After `--fix`, run your tests. These uses are not seen:

- `r.to_owned()` on a reference: without `Clone` it gives the reference back, and the code may still compile. For `r.clone()` the compiler warns, and the derive is kept;
- a macro that picks its code by whether a trait is implemented, and an `impl Deref` that a macro writes;
- code that is not compiled: another platform or feature set (see above), and test cases that a test compiles itself, as `trybuild` does;
- a package outside the workspace's directories that uses a crate with `publish = false` by its path. One inside them, such as `fuzz/` or a package in `exclude`, is found, and the public types it can use are left alone.

## JSON

`--json` prints one object on standard output and nothing else there. The exit code is the same as without it.

```json
{
  "workspace_root": "/path/to/workspace",
  "configurations": ["default features", "all features"],
  "packages": ["my-app", "my-parser"],
  "traits": ["Clone", "PartialEq", "PartialOrd", "Ord", "Hash", "Default", "Serialize", "Deserialize"],
  "clippy": false,
  "candidates": 214,
  "rounds": 4,
  "fixed": false,
  "imports_removed": 0,
  "unused": [
    { "file": "src/model.rs", "line": 12, "type": "Order", "trait": "Hash" }
  ],
  "kept_for_warnings": [
    { "file": "src/table.rs", "line": 5, "type": "Table", "trait": "PartialEq", "warning": "field `loaded` is never read" }
  ],
  "left_out_for_platform": [
    { "file": "src/sys.rs", "line": 40, "condition": "#[cfg(windows)]" }
  ],
  "public_left_alone": 0
}
```

`file` is relative to `workspace_root` and uses `/` on every platform. `line` is the line of the `#[derive(...)]` attribute. `packages` and `traits` have the packages and the traits that were checked, and `clippy` says whether the workspace was compiled with clippy. `kept_for_warnings` has the derives that stay because the compiler warns without them. `left_out_for_platform` has the places that are compiled for no platform that was checked, which the warning above is about. `public_left_alone` is how many derives were not checked because they are on a public type of a library that other crates may use.

The design decisions are in [`docs/adr/`](docs/adr/README.md) and the vocabulary is in [`CONTEXT.md`](CONTEXT.md). How to work on it is in [`CONTRIBUTING.md`](CONTRIBUTING.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
