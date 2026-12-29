# ADR-0009: The traits to check are chosen per run, and a comment keeps a derive

- Status: Accepted
- Date: 2026-12-29

## Context

Every handled trait was checked on every run, and there was no way to say that a derive is wanted although nothing uses it.

On seven real projects, 60% of the unused derives were `Debug`, `Eq` and `Copy`. Those are often there on purpose: `Debug` for the day someone needs to print the value, `Eq` because it is written next to `PartialEq` by habit, `Copy` because the type is small. A report where most lines are of that kind hides the ones worth acting on, and `--fix` turns into a diff of `Debug` removals.

It also kept the report out of CI. The exit code is 1 while anything is unused, and one `Debug` that is kept on purpose is enough for that.

## Decision

**Every handled trait is checked unless the run says otherwise.**

- `--skip <TRAITS>` leaves the derives of those traits alone. `--only <TRAITS>` checks those and no others. The two cannot be given together. A name that is not a handled trait is an error, before anything is compiled.
- The same can be written in `Cargo.toml`, as `skip` or `only` in `[workspace.metadata.underive]`. A package that is not in a workspace has it in `[package.metadata.underive]`. A key that is not known is an error.
- The command line takes the place of the table as a whole: with `--skip` or `--only`, the table is not read. `--all-traits` checks every trait whatever the table says.
- What was asked for is said back on standard error before the search, with the table it came from.
- A derive of a trait that is not checked is not a candidate. It stays, and so does what it needs: with `--skip Eq`, the `PartialEq` of a type that derives `Eq` is used.

**A keep comment takes the derives of one attribute out.**

- `// underive: keep` keeps every derive of the attribute, `// underive: keep Debug, Clone` the ones it names. A name is the trait as it is written in the attribute, or the last segment of that.
- It is on the line above the `#[derive(...)]`, with nothing but other `//` comments between them, or at the end of the attribute's last line.
- A derive that is kept this way is not a candidate.
- A line of a string literal that reads like a keep comment is not one.
- A keep comment that does nothing is a warning: one that is not on a derive attribute, one that names a trait its attribute does not derive, and a `// underive:` comment that asks for something else than `keep`.

## Alternatives considered

- **Leave `Debug`, `Eq` and `Copy` out unless asked**: the first report would be shorter and more of it worth acting on. But the tool says it finds the derives nothing uses, and it would then leave out most of them without being told to. It would also change the result of every run that exists.
- **Count a skipped trait's derive as removable when it decides whether another is used**: `--skip Eq` would then still report a `PartialEq` that only `Eq` needs. Removing it would not compile, so the report would name derives that `--fix` cannot remove.
- **A table per package**: a member could have its own traits. One run then has several selections, and what the report covers depends on the file. A member's table is not read, and a warning says so.
- **A file of its own**, such as `underive.toml`: one more file at the root, for two keys. `Cargo.toml` has a place for the settings of tools.
- **An attribute**, such as `#[underive::keep]`: it is checked by the compiler and survives formatting. A tool attribute needs `#![register_tool]`, which is not stable, and a real attribute macro needs a dependency in every crate that uses it.
- **`#[cfg_attr(all(), derive(Debug))]`**: works today, since a derive behind `cfg_attr` is never touched. It hides the derive from readers and from other tools.
- **A list of types in `Cargo.toml`**: the decision would be far from the type, and would go stale when the type is renamed. Type names are not unique in a workspace.
- **A keep comment anywhere above the type**, across doc comments and other attributes: the comment would be found from further away. What it belongs to is less clear with two derive attributes, and the rule is harder to state.

## Consequences

- A workspace can hold itself to an exit code of 0 in CI: skip the traits it keeps as a rule, and mark the single derives it wants.
- With `--skip Debug,Eq,Copy` the reports get much shorter: 2 where it was 36 in `fd`, 31 where it was 158 in `ripgrep`, 28 where it was 44 in `just`. Part of that is what the skipped derives hold in place, mostly `PartialEq` under `Eq` and `Clone` under `Copy`.
- A report made with a selection is not the whole answer, and the JSON says which traits were checked, in `traits`.
- The comment is text. The compiler does not check it, so a wrong one is found only by the warnings above, and only when cargo-underive runs.
- A formatter that moves a comment away from its attribute turns the keep comment off. rustfmt leaves both places alone.
- The table has two keys. The flags that add check configurations (`--features`, `--target`) are not in it.

## Open questions

- Whether the check configurations belong in the table too, so that CI and a local run compile the same. Answered by ADR-0011: they do.
