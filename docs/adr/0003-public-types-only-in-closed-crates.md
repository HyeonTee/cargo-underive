# ADR-0003: Examine public types only in crates that are not published

- Status: Accepted
- Date: 2026-12-27

## Context

The search (ADR-0001) sees only the code in the workspace. A public type in a published library is also used by code outside it, which the search cannot compile. Removing `Clone` from such a type can compile everywhere in the workspace and still break every downstream user; it is a breaking change to the public API.

Many workspaces, on the other hand, are split into crates only for structure. Their crates are never published, and `pub` there means "visible to the other crates of this workspace".

## Decision

Whether a derive on a public type is a candidate depends on whether its crate can have users outside the workspace.

- In a closed crate (`publish = false` in its manifest), every derive in scope is a candidate, on public types too. The workspace is compiled as a whole, so uses from other member crates are seen.
- In any other crate, only derives on types that are not declared `pub` are candidates. `pub(crate)`, `pub(super)`, `pub(in ...)` and private types count as not public.
- "Declared `pub`" is read from the type's own visibility keyword. Whether the type is actually reachable from the crate root is not computed: a `pub` type in a private module is treated as public.
- Binary targets follow the same rule as their package. A package that is only a binary and is meant to be published with `cargo install` has no library users, but it is not treated specially in 0.1.

## Alternatives considered

- **Never examine public types**: safe everywhere, but in a workspace of unpublished crates most types are `pub`, and the tool would find almost nothing there.
- **Always examine public types, with a warning**: it turns every run on a library into a list of proposed breaking changes.
- **Compute real reachability from the crate root**: it would let a `pub` type in a private module be a candidate. It needs name resolution across re-exports and glob imports, which is a large amount of work for a small gain.
- **A flag to opt in instead of reading `publish`**: the manifest already states the fact the decision depends on. A flag to override it (`--include-public`) can be added later without changing the default.

## Consequences

- A workspace gets the full benefit by marking its internal crates `publish = false`, which is good practice anyway. The README says so.
- A published library gets a report on its private types only.
- A `pub` type inside a private module of a published crate is skipped, although removing its derives would be safe.
