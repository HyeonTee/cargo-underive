# ADR-0005: Cap the lints by running as the compiler wrapper of the workspace

- Status: Accepted
- Date: 2026-12-28

## Context

Removing a derive often leaves an import unused: `use serde::Serialize;` is only there for `#[derive(Serialize)]`. That is a warning, and the search (ADR-0001) does not care about warnings.

Many workspaces turn warnings into errors, with `#![deny(warnings)]` in a crate, `[lints]` in a manifest, or `RUSTFLAGS="-D warnings"` in the environment. There the leftover import fails the compile. The error names no type and no trait, so the search can only conclude that the derive is used. In 0.1.0 such derives were kept, and the README told users to run without denied warnings, which for a lint level written in the source means editing the source.

The compiler has a switch for exactly this: `--cap-lints warn` lowers every denied lint to a warning. The question is how to pass it to the workspace's crates without disturbing anything else.

## Decision

While it compiles, cargo-underive sets `RUSTC_WORKSPACE_WRAPPER` to its own binary. cargo then starts that binary in place of the compiler for the crates of the workspace, and the binary runs the real compiler with `--cap-lints warn` added.

- The binary knows it was started as the wrapper by an environment variable that it sets itself next to `RUSTC_WORKSPACE_WRAPPER`. In that mode it does nothing but run the compiler and pass on its exit code.
- Every compile of a run goes through the wrapper, the first one of the unchanged workspace included.
- If the user already has `RUSTC_WORKSPACE_WRAPPER` set, it is left alone and the lints are not capped. Two wrappers cannot be chained.
- If the compiler is already given `--cap-lints`, nothing is added.

## Alternatives considered

- **Set `RUSTFLAGS`**: the environment variable replaces the `rustflags` of the user's cargo configuration instead of adding to them, so a workspace that needs `--cfg` or linker flags from its configuration would stop compiling. It also applies to every dependency and makes cargo build all of them again.
- **Remove the unused import as part of each round**: the search would track import edits next to derive edits, and every round that hits a denied lint would need a second compile. It solves only the lints whose fix is known.
- **Keep telling users to turn the lint level down**: it is the one thing a tool that edits and restores source files can do for them.

## Consequences

- A workspace with denied warnings is searched like any other. A workspace that already has denied warnings in it, and so does not pass `cargo check`, still passes the first compile here.
- cargo keeps what it compiles through a wrapper apart from what it compiles without one. The first run compiles the workspace's own crates again, not the dependencies, and the user's own `cargo check` results are not replaced by the search's.
- The warnings stay visible to cargo-underive, which is what lets `--fix` remove the imports that are left unused.
- The binary has two entry points. A test of the wrapper mode needs the built binary, so it lives in `tests/cli.rs`.
