# ADR-0014: Leave a derive alone when a compile without it can mean something else

- Status: Accepted
- Date: 2026-12-30

## Context

A derive is unused when the workspace compiles without it (ADR-0001). That answer is wrong where the code compiles without the derive because something else takes its place. Two such cases were found with nothing said by the compiler or clippy:

- **A type that implements `Deref`.** A method is looked up on the type and then on what it derefs to. For `struct Item { name: String, rank: u32 }` that derefs to `String`, `a.cmp(b)` compares the names alone once `Ord` is gone, and a sorted list has another order. `item.clone()` gives a `String`.
- **A `#[serde(...)]` attribute that another macro reads.** `ts-rs` and `schemars` take `rename_all` from it. When the last serde derive goes, the attribute goes with it (ADR-0001), and the generated type has other field names.

Both change what a program does, and `--fix` makes the change.

## Decision

Such a derive is not a candidate. It is left alone, and the run says how many there are and on which types.

- **`Deref`**: on a type that implements `Deref`, the derives of the traits with a method that takes `self`: `Debug`, `Clone`, `PartialEq`, `PartialOrd`, `Ord`, `Hash` and `Serialize`. `Copy`, `Eq`, `Default` and `Deserialize` have none, and stay candidates. A type implements `Deref` when the workspace has an `impl` of a trait with that name for a type with its name, or when it has a derive with that name. Types are told apart by name alone, so a type that shares the name is left alone as well.
- **serde**: on a type with a `#[serde(...)]` attribute, `Serialize` and `Deserialize`, when the type also has a derive that is not handled or an attribute that the language does not define. What is behind `cfg_attr` counts as if its condition held.

## Alternatives considered

- **Report them apart, as derives that may be unused**: the user would have to find every method call to know. That is the work the tool is there to do.
- **Look for the method calls**, and leave the derive alone only when there is one: a call can be written by a macro of another crate, and `.clone()` is in nearly every workspace.
- **Compile with an `impl` that makes the call ambiguous**, so that the compiler reports it: it would be exact. It means adding code to the source, and the wording of one more error to read.
- **A list of the crates that read serde attributes**: it is never complete, and a crate that is missing from it is a wrong report.
- **Remove the serde derive and keep the attribute**: it compiles only where the other macro declares the attribute, and needs another edit where it does not.

## Consequences

- Some unused derives are no longer found: on wrappers with `Deref`, and `Serialize` and `Deserialize` next to a derive such as `thiserror::Error` that reads no serde attribute.
- `r.to_owned()` on a reference gives a reference once `Clone` is gone, and nothing warns. That is still not seen when the rest of the code compiles with a reference.
- An `impl Deref` that a macro writes is not seen.
- A macro that picks its code by whether a trait is implemented (autoref specialization) is not seen (ADR-0001).
- The README says what is not seen, and to run the tests after `--fix`.
