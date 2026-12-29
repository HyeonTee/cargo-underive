# ADR-0011: The check configurations of a workspace can be written in Cargo.toml

- Status: Accepted
- Date: 2026-12-29

## Context

A compile only answers for the code it compiled (ADR-0006). A workspace with code for another platform, or with a use that only shows with a certain feature off, has to be searched with `--target`, `--features` or `--no-default-features`, and those were flags of the command line only.

That left the right answer to memory. A run without `--target x86_64-pc-windows-msvc` reports the derives that only `#[cfg(windows)]` code uses, and `--fix` then removes them and breaks the build for Windows. Whoever runs the tool has to know which flags the workspace needs, on every run, and so does every CI job.

The `underive` table of `Cargo.toml` held the traits to check and whether to use clippy (ADR-0009, ADR-0010). ADR-0009 left open whether the check configurations belong there too.

## Decision

The table has three more keys, with the meaning of the flags:

```toml
[workspace.metadata.underive]
targets = ["x86_64-pc-windows-msvc"]
features = [["tls", "json"], ["std"]]
no-default-features = true
```

- `targets` is a list of target triples, as `--target` gives one each time.
- `features` is a list of lists. Each inner list is one compile, as each `--features` is.
- `no-default-features` adds the compile without the default features.
- The command line adds to the table and never takes from it. A configuration that is in both is compiled once.
- A configuration from the table must compile as it is, like one from the command line: a target that is not installed or a feature that does not exist is an error.

## Alternatives considered

- **The command line takes the place of the table**, as it does for the traits (ADR-0009): for the traits either choice is right, and the last word should be the user's. Here a compile less can report a used derive. Adding is the only direction that cannot do that.
- **`features` as a list of names**, like the `features` of a dependency: `["tls", "json"]` would read as one compile with both, or as two compiles, and both readings are plausible. A list of lists has one reading, and a list of names is refused with an error.
- **Find the platforms from the `#[cfg]`s in the source**: the tool sees that code for Windows exists. It cannot compile for a target that is not installed, and installing one is not its place. It would be a hint to print, not a configuration.
- **A flag to leave the table out**: nothing yet needs a search with fewer compiles than the workspace asks for.

## Consequences

- A workspace states once what a search of it has to compile, and every run and every CI job compiles the same.
- A run on a machine without one of the targets fails with an error that names it, where it used to give a wrong answer without a word.
- The table has six keys.
- The compile with all features is still added on its own, and is still the only configuration that may fail (ADR-0006).

## Open questions

- Whether to say so when the source has code for a platform that no configuration compiles. Answered by ADR-0012: it does.
