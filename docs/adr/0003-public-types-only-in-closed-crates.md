# ADR-0003: Examine public types only in crates that are not published

- Status: Accepted
- Date: 2026-12-27

## Context

The search (ADR-0001) sees only the code in the workspace. A public type in a published library is also used by code outside it, which the search cannot compile. Removing `Clone` from such a type can compile everywhere in the workspace and still break every downstream user; it is a breaking change to the public API.

Many workspaces, on the other hand, are split into crates only for structure. Their crates are never published, and `pub` there means "visible to the other crates of this workspace".

## Decision

Whether a derive on a public type is a candidate depends on whether its crate can have users outside the workspace.

- In a closed crate (first of all one with `publish = false` in its manifest), every derive in scope is a candidate, on public types too. The workspace is compiled as a whole, so uses from other member crates are seen.
- A member with `publish = false` that a package outside the workspace depends on by a path is not closed, and neither are the members it depends on in turn. Such a package is one in `exclude`, or one with a workspace of its own, as `cargo fuzz` makes it. The packages under the workspace's directories are looked at, with `cargo metadata`, and the run names what it found. One that is elsewhere on the disk is not seen.
- In any other crate, only derives on types that are not declared `pub` are candidates. `pub(crate)`, `pub(super)`, `pub(in ...)` and private types count as not public.
- "Declared `pub`" is read from the type's own visibility keyword. Whether the type is actually reachable from the crate root is not computed: a `pub` type in a private module is treated as public.
- A package without a library target is closed as well, whatever its `publish` says. Other crates can only depend on a library, so a package of binaries, tests, examples and benchmarks has no users outside itself, even when it is published for `cargo install`. (Added in 0.2. In 0.1 such a package followed the `publish` rule alone.)
- In a package with a library and other targets, a file that is in no library target is treated the same way: the public types in `src/main.rs` and in the modules only the binary declares are candidates. Which files a target is built from is read from the compiler's dependency files after the first compile, in every check configuration. A file that the library and the binary both declare is part of the library. (Added in 0.3. In 0.2 such a package followed the `publish` rule for all its files.)
- A file the library declares only under a condition that holds in no check configuration, such as a platform, and that a binary declares as well, is taken for the binary's alone.
- A run says how many derives it leaves alone because they are on a public type of a library, and the JSON has the number in `public_left_alone`.

## Alternatives considered

- **Never examine public types**: safe everywhere, but in a workspace of unpublished crates most types are `pub`, and the tool would find almost nothing there.
- **Always examine public types, with a warning**: it turns every run on a library into a list of proposed breaking changes.
- **Compute real reachability from the crate root**: it would let a `pub` type in a private module be a candidate. It needs name resolution across re-exports and glob imports, which is a large amount of work for a small gain.
- **A flag to opt in instead of reading `publish`**: the manifest already states the fact the decision depends on. A flag to override it (`--include-public`) can be added later without changing the default.
- **Compile the packages outside the workspace as well**: a fuzz crate needs a nightly compiler and flags of its own, and each has its own lock file and target directory.

## Consequences

- A workspace gets the full benefit by marking its internal crates `publish = false`, which is good practice anyway. The README says so.
- A published library gets a report on its private types only.
- A `pub` type inside a private module of a published crate is skipped, although removing its derives would be safe.
