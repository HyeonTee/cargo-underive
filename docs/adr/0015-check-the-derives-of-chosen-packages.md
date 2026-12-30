# ADR-0015: A run can check the derives of chosen packages, and still compiles the whole workspace

- Status: Accepted
- Date: 2026-12-30

## Context

A run looks at the derives of every member. In a large workspace that is a long report and a large `--fix` diff, where a person wants to go through one package, or owns only one.

`cargo check -p <name>` compiles that package and what it depends on, and not the packages that depend on it. Those are the ones that use its public types. In a crate with `publish = false` such types are candidates (ADR-0003), so a search that compiled only the chosen package would report derives that the rest of the workspace needs, and `--fix` would break it.

## Decision

- `--package <NAME>`, or `-p`, limits the candidates to the derives of that package. It can be given more than once. Without it every member is checked.
- What is compiled does not change: the whole workspace, in every check configuration.
- A name that is not a member of the workspace is an error, before anything is compiled. The name is the one in `[package]`, and patterns are not read.
- The run says which packages it checks, and that the whole workspace is compiled. What it says about derives that are left alone or have a keep comment is about those packages only.
- The JSON has the packages that were checked in `packages`, also when that is every member.

## Alternatives considered

- **Compile only the chosen package**: faster, and wrong for every public type of a crate that is not published.
- **Compile the chosen package and the members that depend on it**: right, and it leaves out the members that have nothing to do with it. cargo unifies the features of the packages it compiles together, so the result could differ from the one for the whole workspace. Those members are compiled once and are not built again in later rounds, so there is little to gain.
- **`--exclude <NAME>`**: the opposite choice. It can be added if somebody asks for it.
- **A key in the `underive` table**: a package that is left out there would stay unchecked with nobody thinking of it. This is a choice for one run.
- **Patterns, as `cargo -p 'my-*'` reads them**: the flag can be given more than once, and patterns can be added later without changing what a name means.

## Consequences

- The first compile takes as long as without the flag. The later rounds are fewer and build less, since fewer derives are removed.
- A derive that is not checked stays, and keeps what it needs. If an unused `Debug` in another package needs the `Debug` of a type in this one, the latter is reported only by a run that checks both.
- The other way round, a run with `--package` can find a derive that the full run misses. Types with the same name are put back together when an error does not show which one it means (ADR-0002), and with fewer candidates there are fewer of those. In `ripgrep`, where eight structs are called `Config`, `-p ripgrep` finds two unused `Debug` more than the run for all ten packages.
- A run with `--package` is not the whole answer. For an exit code in CI, run it without.
