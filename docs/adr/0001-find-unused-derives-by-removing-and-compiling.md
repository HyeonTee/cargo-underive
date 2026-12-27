# ADR-0001: Find unused derives by removing them and compiling

- Status: Accepted
- Date: 2026-12-27

## Context

The compiler does not report a trait implementation that nothing uses, so there is no warning to read. Whether a derive is used depends on method calls, trait bounds, other derives on containing types, macros and formatting strings anywhere in the workspace. Only the compiler resolves all of these.

There are two ways to get the compiler's answer: ask it from the inside, as a custom driver that links against the compiler's internals, or ask it from the outside, by changing the source and seeing whether it still compiles.

## Decision

A derive is unused if the workspace still compiles without it. cargo-underive finds the unused derives by experiment.

- It removes every candidate at once, compiles the workspace with `cargo check --workspace --all-targets --message-format=json`, restores the candidates the errors point to, and repeats. Each repetition is a round. The search ends when a round has no errors; the candidates still removed are the unused derives.
- When a derive is removed, its helper attributes are removed with it, as soon as no remaining derive on that type owns them. They come back when the derive is restored.
- Before the first round it compiles the unchanged workspace. If that fails, it stops without changing anything.
- It uses the `cargo` and `rustc` the workspace already uses, on the stable channel. It links against no compiler internals.

A prototype of this loop on a crate with 27 derives on 7 types finished in 4 rounds and gave the right verdict for all 27. The chains were resolved by the rounds themselves: restoring `Clone` on a struct made the next round ask for `Clone` on its fields, and restoring `Copy` made the next round ask for `Clone`.

## Alternatives considered

- **A custom compiler driver** (`rustc_private`): it could list the trait implementations that no code selects, in one compile and with no source edits. But it only works with the exact nightly it was built against, so it has to be rebuilt and released for every compiler version, and users have to install a matching toolchain. For a tool maintained by one person that cost decides it.
- **Removing one derive at a time**: every verdict is certain and no error has to be read. It needs one compile per candidate, which is hundreds of compiles on a real workspace.
- **Static analysis of the source with `syn`**: it cannot see trait bounds satisfied through generics, uses inside macro expansions, or derives used only by other derives. It would report used derives as unused.
- **rustdoc JSON or rust-analyzer's "find usages"**: neither records which implementation a call or a bound resolved to.

## Consequences

- The tool works on stable Rust and keeps working across compiler versions, as long as the errors can still be read (ADR-0002).
- The verdict is exactly "does it compile", for the configurations that were compiled. A derive used only under another feature set, another target, or only in a doctest is reported as unused. Checking several check configurations narrows this; doctests stay uncovered, because `cargo check` does not compile them.
- A removal can compile and still change behaviour when a macro picks different code depending on whether a trait is implemented (autoref specialization, `assert_not_impl_all!`). This is rare. The documentation says so and tells users to run their tests after `--fix`.
- The search costs several full checks of the workspace. On a large workspace that is minutes, not seconds.
- The source files are edited during the search (ADR-0004).
