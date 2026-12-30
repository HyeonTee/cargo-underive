# Changelog

Notable changes to cargo-underive. It follows [Semantic Versioning](https://semver.org/); before 1.0, a minor version may change the command line and what is reported.

## 0.12.0 (2026-12-30)

- Types that share a name are told apart when an error does not show which one it means: by how near they are to the error, and by a second look at the end when that does not decide. They were all counted as used, so unused derives on them were missed: 4 in `just`, which now has 48, and 4 in `ripgrep`, which has 162. This matters more with the 1.103 nightly, which names fewer places in its errors.

## 0.11.0 (2026-12-30)

- `--package <NAME>` (`-p`) checks the derives of that package and no others. The whole workspace is still compiled, so a derive that another package uses is not reported. The JSON has the packages that were checked in `packages`.
- A run says how many derives it did not check because they are on a public type of a library, which other crates may use. The JSON has the number in `public_left_alone`.

## 0.10.0 (2026-12-30)

- A derive with methods, such as `Clone`, `Ord` or `Hash`, on a type that implements `Deref` is left alone. Without it, a call went to the type behind the `Deref` and still compiled, so `--fix` could change what a program does: a list was sorted by one field where it was sorted by two.
- `Serialize` and `Deserialize` are left alone on a type with `#[serde(...)]` attributes next to another derive or attribute macro. The attributes went with the last serde derive, and `ts-rs` or `schemars`, which read them too, then generated other names.
- A public type of a crate with `publish = false` is left alone when a package outside the workspace uses the crate by its path, such as `fuzz/`. Its uses are not compiled, and the derives they need were reported.
- A type that is declared in a block, a `let`, a match arm or a field under a `#[cfg(...)]` that is not compiled is no longer reported. The condition was read on items and methods only.
- The README says what a compile cannot see, and to run the tests after `--fix`. It said that a derive that is used is never reported, which was too much.
- When a run is killed in a way it cannot catch (SIGKILL, out of memory, power loss), the next run puts the source files back. The original content was only in memory, so the files stayed without their derives, and with `--allow-dirty` that was mixed with uncommitted work. The originals are now also in the target directory while a run edits files.
- A source file that is saved by somebody else while a run is going on is no longer written over. The run stops, puts the other files back, leaves that one as it is, and says where its content from before the run is.
- Ctrl-C while `--fix` removes unused imports puts those imports back. They could stay removed from a workspace that needs them, and the message said that they had not been removed.
- Uncommitted changes are also noticed in a member that is outside the workspace root, and such a run is refused without `--allow-dirty`.
- A file that could not be written to the end, as on a full disk, is no longer passed over when the files are put back.
- A second run on a workspace is refused while another one edits its files.

## 0.9.1 (2026-12-29)

- A field that is never read no longer keeps `Default` and `Deserialize`, which read nothing, and a variant that is never constructed no longer keeps `PartialEq`, `PartialOrd`, `Hash` and `Serialize`, which build nothing. They were listed as kept for a warning they have nothing to do with, and are now reported when nothing else uses them.
- A type whose parameter has a default, as `struct Plan<S = Step>`, is shown as `Plan` in an error, and the 1.103 nightly names only it where 1.101 also names `Step`. Such an error is now read as being about `Step`, where it took a bisection: with that nightly, `just` is searched in 14 rounds where it was 44, with the same result.
- A type mismatch that differs only by a reference, as expected `Config`, found `&Config`, is read as a missing `Clone` at once, and no longer as a guess that a second look has to confirm.
- The repository builds with Rust 1.101. The oldest compiler that is supported is still 1.89.

## 0.9.0 (2026-12-29)

- A run warns when the source has code that is compiled for no platform that is checked, such as `#[cfg(windows)]` on Linux, and names the places. A derive that only such code uses is reported as unused, and nothing said so before. `--target`, or `targets` in `Cargo.toml`, adds the platform. The branches of `cfg_if!` and `cfg_select!` and a `#[cfg_attr(..., path = "...")]` are read too.
- `--skip-target`, or `skip-targets` in `Cargo.toml`, says that the code for a platform is left out on purpose, and the run does not warn about it. The target need not be installed.
- The JSON has those places, in `left_out_for_platform`.
- With `--clippy`, the list of kept derives says "the compiler or clippy warns".
- The release workflow starts itself again when GitHub gave a job no runner.

## 0.8.0 (2026-12-29)

- The check configurations of a workspace can be written in `Cargo.toml`, as `targets`, `features` and `no-default-features` in `[workspace.metadata.underive]`, so that a run does not depend on someone remembering `--target`. The command line adds to the table.
- With `--clippy`, two more lints of clippy are read: `derive_partial_eq_without_eq` and `needless_pass_by_value`. The result was right before, and took many more compiles: 187 rounds where it is 12 now, in a workspace with the pedantic and the nursery lints on.
- While the unchanged workspace is compiled, a line every ten seconds says how far cargo is. The first compile of a workspace builds every dependency, and nothing was printed while it did.

## 0.7.0 (2026-12-29)

- `--clippy` compiles with `cargo clippy` in place of `cargo check`, so that a derive is also kept when the workspace compiles without it only with a new warning of clippy, and `--fix` leaves a workspace that still passes `cargo clippy -- -D warnings`. That happened with `Copy` on a type whose `to_*` or `as_*` method takes `self` by value (`wrong_self_convention`). `clippy = true` in the `underive` table of `Cargo.toml` asks for the same. The JSON says whether clippy was used, in `clippy`.

## 0.6.0 (2026-12-29)

- `--skip <TRAITS>` leaves the derives of those traits alone, and `--only <TRAITS>` checks those and no others: `cargo underive --skip Debug,Eq,Copy`. The same can be written in `Cargo.toml`, as `skip` or `only` in `[workspace.metadata.underive]`, or in `[package.metadata.underive]` for a package that is not in a workspace. The command line takes the place of the table, and `--all-traits` checks every trait whatever the table says.
- A comment on a derive attribute keeps its derives: `// underive: keep` for all of them, `// underive: keep Debug, Clone` for the ones it names. It is on the line above the attribute or at the end of it. A keep comment that does nothing is reported as a warning.
- The JSON has the traits that were checked, in `traits`.
- A release has a prebuilt binary for Linux (x86_64 and aarch64, linked against musl), macOS (x86_64 and aarch64) and Windows (x86_64), so `cargo binstall cargo-underive` installs without compiling.

## 0.5.0 (2026-12-29)

- A derive is no longer reported as unused when the workspace compiles without it only with a warning it does not have now, so `--fix` no longer leaves new warnings behind. That happened with `.clone()` on a reference (the compiler warns that the call does nothing), with a field that only a derived `PartialEq`, `Hash` or `Serialize` reads (the field is never read), and with a lint the workspace turned on, such as `missing_debug_implementations`. Those derives are listed after the result with the warning, and in `kept_for_warnings` in the JSON. Only the compiler's own lints count, at the levels the workspace gives them; clippy is not run.
- A derive that only a doc test uses is no longer reported as unused. `cargo check` does not compile doc tests, so `--fix` could leave a workspace whose `cargo test` fails: in a crate with `publish = false`, on a `pub` type of its library. The doc tests are now compiled, and not run, whenever such a derive is removed. That builds the libraries once before the search; a published library and a package of binaries are searched as before. If the doc tests do not compile as they are, the derives on the public types of libraries are left alone, with a warning.
- The source files are put back when the process is asked to end with SIGTERM or SIGHUP, as they already were after Ctrl-C: when a CI job is cancelled, a `timeout` runs out or the terminal is closed. Before, such a signal left the files with the derives removed. The cargo that is running is stopped too, so the files are back at once.
- A comparison error is read from its operator. The 1.103 compiler, which is nightly now, no longer says which trait is missing when references are compared (``cannot compare `&Order` ``), and a search then had to bisect: on ripgrep it took 37 compiles where it now takes 10.

## 0.4.0 (2026-12-28)

- `--target <TRIPLE>` also compiles for that platform, so that a derive only `#[cfg(windows)]` code uses is not reported from Linux.
- `--verbose` prints the compiler errors that a round could not read and had to guess about.
- A set of derives that did not compile is not compiled a second time, which saves a compile or two when the search bisects.

## 0.3.0 (2026-12-28)

- In a package with a library and a binary, the public types in the files that only the binary is built from are examined. Before, the library made the whole package off limits.
- One run finds what used to take two. After a search that had to bisect, the derives it put back are tried again, since some were only needed by derives that turned out to be unused.
- A type mismatch that differs only by a reference (`Vec<&Order>` where `Vec<Order>` is expected) is read as a missing `Clone`, which saves the bisection for `value.clone()` on a reference.
- When removing an unused import breaks another target, only the imports the errors name are kept. Before, the whole file kept its unused imports.

## 0.2.0 (2026-12-28)

- `--fix` removes the imports that the removed derives leave unused. Imports that were unused before are not touched.
- A workspace with features is also compiled with all features. A derive that is only used behind a feature is no longer reported, and types behind a feature are examined. `--features` and `--no-default-features` add more check configurations.
- In a package without a library target, public types are examined too, since no other crate can depend on it.
- `--json` prints the result as JSON.
- A workspace where warnings are errors (`#![deny(warnings)]`, `-D warnings`) is searched like any other. Before, a derive whose removal left an unused import was kept there as if it were used.

## 0.1.0 (2026-12-28)

The first release.

- `cargo underive` reports the derives a workspace compiles without, and `cargo underive --fix` removes them.
- It handles the standard derives (`Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Default`) and serde's `Serialize` and `Deserialize`, with the `#[serde(...)]` and `#[default]` attributes that belong to them.
- Public types are examined only in crates with `publish = false`.
- Code under a `#[cfg]` other than `#[cfg(test)]`, files outside every target, and derives in macros are left alone.
