# ADR-0002: Read compiler errors to decide what to restore, and fall back to bisection

- Status: Accepted
- Date: 2026-12-27

## Context

After a round fails (ADR-0001), cargo-underive has to decide which removed candidates to restore. The compiler's errors say which, but in prose: `the trait bound `Id: Hash` is not satisfied`, `` `Inner` doesn't implement `Debug` ``, `consider annotating `Pt` with `#[derive(PartialEq)]``. The JSON output gives the message, the error code, child notes and spans, but no field that names the missing implementation. The wording is not a stable interface and changes between compiler versions.

In the prototype every error could be read this way: 15 errors over 3 rounds, with the codes E0277, E0369, E0599 and E0382.

## Decision

Errors are read to find what to restore, and the reading is never trusted to be complete.

- Attribution takes an error and returns pairs of (type name, trait name), from the message, the child notes and the span labels. The compiler's own `consider annotating ... with #[derive(...)]` help is used first, then the known message shapes for each error code.
- A pair restores a candidate only if that candidate was removed in this search. Attribution can never add a derive the source did not have.
- Types are matched by their last path segment, without generic arguments. If several types in the workspace share that name, the error's spans often show the file that defines the one it means (the place of the suggested `#[derive]`, or a span on `struct Name`), and only the candidate in that file is restored. When the error shows no such file, the candidate is restored on all of them.
- Traits are matched by their last path segment.
- A type is shown without the arguments that are the defaults of its parameters: `Plan<Step>` is `Plan` for `struct Plan<S = Step>`. A derive on `Plan` asks the same trait of `S`, so an error that `Plan` is without a trait, while the derive on `Plan` is in place, stands for the types in the defaults of its parameters. The 1.101 compiler names the inner type itself for a missing `Debug`, and the 1.103 nightly only the outer one.
- A type mismatch that differs only by references, as expected `Config`, found `&Config`, is a need for `Clone` on the type behind the reference. `config.clone()` on a `&Config` copies the reference when `Config` is not `Clone`, and nothing else that a removed derive does puts a reference where the value was.
- If a round has errors but restores nothing, the search switches to bisection: it restores half of the removed candidates and compiles again, and continues until the used ones are isolated. Restoring every candidate gives back the original source, which compiles, so the search always ends.
- A set of derives is reported as unused only after a compile without exactly that set has succeeded. Attribution decides how many compiles the search takes, never what it reports.
- A search that had to guess looks again. A loose reading or a bisection can restore a derive that is not used: while one half is tried the other half is present, and its derives can ask for others (a derived `PartialEq` on a struct needs `PartialEq` on the types of its fields). The candidates that were still removed at the first guess and ended up restored are tried once more on top of the result, and again as long as that finds more. A search that never guessed restores only derives that are used and is not repeated. (Added in 0.3.)
- When in doubt, restore. Reporting a used derive as unused breaks the user's build after `--fix`; keeping an unused derive only makes the report shorter.

## Alternatives considered

- **Bisection only**: it needs no knowledge of error messages and cannot go stale. Most derives in real code are used, and bisection needs a number of compiles proportional to the number of used derives, so it is far slower than reading one round's errors, which names most of them at once.
- **Reading only the machine-applicable suggestions**: the `#[derive(...)]` suggestion is structured, but the compiler does not give it for every case (a missing `Copy` shows up as a use of a moved value, a missing derive behind a generic bound has no suggestion).
- **Matching types by full path**: errors usually print the shortest name that is unambiguous at the error site, not a full path, so a full-path match would miss most of them.

## Consequences

- A new compiler version can change a message so that it is no longer attributed. The result stays correct, because of bisection, and the search gets slower. CI runs the fixtures against the stable, beta and nightly compilers so that this is noticed before users see it.
- Two types with the same name are restored together when the error does not show which one it means. An unused derive on one of them can then be missed.
- The message shapes live in one module (`attribute`), each with a test that feeds it a recorded diagnostic.
- On eight projects with the 1.103 nightly, no round has to guess. Before the two readings above were added, `just` took 44 rounds where it takes 14, with eight bisections for the errors that name `Recipe` for `Recipe<Dependency>`.
