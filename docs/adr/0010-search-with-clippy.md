# ADR-0010: A search can compile with clippy, and then clippy's warnings keep a derive too

- Status: Accepted
- Date: 2026-12-29

## Context

A derive is used when the workspace compiles without it only with a new warning (ADR-0008). The warnings were the compiler's. Many workspaces hold themselves to clippy as well, and clippy has lints that depend on a derive.

The one that was met is `wrong_self_convention`. clippy accepts a `to_*` or `as_*` method that takes `self` by value when the type is `Copy`, and warns when it is not. In `hoga`, nothing else needed `Copy` on one such type, so the derive was reported, and `--fix` left a workspace that fails `cargo clippy -- -D warnings`. ADR-0008 left this open.

## Decision

**With `--clippy`, or `clippy = true` in the `underive` table of `Cargo.toml`, every compile of the search is `cargo clippy` in place of `cargo check`.**

- The warnings are then clippy's as well as the compiler's, at the levels the workspace gives them. The rule of ADR-0008 is unchanged: a compile with a warning that the unchanged workspace does not have fails the round.
- The lints are capped at warnings as before (ADR-0005). `cargo clippy` is itself the compiler wrapper of the workspace's crates, so the cap is passed to it as an argument: `cargo clippy ... -- --cap-lints warn`. cargo-underive is not the wrapper in these compiles.
- It is off unless asked for. When it is asked for and clippy is not installed for the toolchain, that is an error before anything is compiled.
- The doc tests are compiled as before, without clippy (ADR-0007).
- A lint on a method names the method and not the type, and one on a derive names the trait. The search adds to each new warning the type whose `impl` block it is in and the type whose derive attribute it is on, read from the file as it is in that round. The attribution uses them for the lints it knows:
  - `clippy::wrong_self_convention` is about `Copy` on the type of the impl.
  - `clippy::derive_partial_eq_without_eq` is about `Eq` on the type of the derive attribute.
  - `clippy::needless_pass_by_value` is about `Copy` on the type of the argument, which the warning points at.
- A warning it cannot read is found by guessing and bisection, as an error is (ADR-0002).

## Alternatives considered

- **Always compile with clippy when it is installed**: a workspace that uses clippy would be right without a flag. One that does not would lose derives to lints it never asked for, and every search would take longer.
- **Find out whether the workspace uses clippy**, from a `clippy.toml`, a `[lints.clippy]` table or the CI files: clippy is most often run with no trace in the repository. A wrong guess changes the result without a word.
- **Keep cargo-underive as the wrapper and have it start `clippy-driver`**: the compiles would be `cargo check` in both modes. cargo keeps the artifacts of a workspace's crates by the path of the wrapper, so a compile with clippy would take the cached result of one without it, and its warnings with it. `cargo clippy` keeps its own.
- **Read every lint of clippy that depends on a derive**: there are several, and they change between versions. Three are read because they were met: on five projects, they were all the new warnings of clippy after 312 derives were removed, with the pedantic and the nursery lints on. The others are still found, with more compiles.
- **Use the impl a warning is in for every lint**: the derive a warning is about is often not on that type, as when a method takes a value whose `Copy` is gone. The derives of the wrong type would be put back and listed as kept.

## Consequences

- With `--clippy`, a workspace has the warnings of clippy after `--fix` that it had before, and no others. In `hoga`, `Copy` and `Clone` of the type above are kept, and 77 derives are reported where it was 79.
- The search takes about as long as before when the new warnings are read: 33 seconds where it was 31 in `hoga`. A warning that is not read costs a bisection, which there was 25 rounds for 10. With the pedantic and the nursery lints on, a workspace of 213 candidates took 187 rounds while only the first lint was read, and 12 with all three.
- A first run with clippy compiles the workspace's crates again, since cargo keeps the results of `cargo check` and `cargo clippy` apart.
- With clippy, the report says "the compiler or clippy warns" above the derives that are kept. It does not say which of the two a warning is from.
- The JSON says whether clippy was used, in `clippy`.
- The table in `Cargo.toml` has a third key.

## Open questions

- Which other lints of clippy are worth reading. `--verbose` shows the warnings a round could not read.
