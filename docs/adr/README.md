# Architecture decision records (ADR)

This directory records decisions that are hard to reverse, or that will later prompt the question "why was it done this way?".

## Rules

1. The file name is `NNNN-short-english-summary.md`, numbered in order. Numbers are never reused.
2. A new ADR starts as a copy of [`template.md`](template.md).
3. An accepted ADR must match the implementation. When a decision changes, edit that ADR directly and change the implementation in the same commit. An ADR holds only the decision currently in force; the reason for the change goes in the commit message.
4. Only when a decision is dropped entirely and moved to another ADR does the old ADR's status change to `Superseded (ADR-NNNN)`.
5. An "Open questions" entry is deleted once it is answered, and the answer is written in that ADR's decision.
6. When you add an ADR, add it to the index below too.

The words used in the ADRs are defined in [`CONTEXT.md`](../../CONTEXT.md).

## Status

- `Proposed`: under discussion; it does not have to be followed yet.
- `Accepted`: it must be followed.
- `Superseded (ADR-NNNN)`: no longer in force.
- `Withdrawn`: retracted without a replacement.

## Index

| Number | Title | Status |
|---|---|---|
| [0001](0001-find-unused-derives-by-removing-and-compiling.md) | Find unused derives by removing them and compiling | Accepted |
| [0002](0002-attribute-errors-and-fall-back-to-bisection.md) | Read compiler errors to decide what to restore, and fall back to bisection | Accepted |
| [0003](0003-public-types-only-in-closed-crates.md) | Examine public types only in crates that are not published | Accepted |
| [0004](0004-search-in-place-and-restore.md) | Search in the working tree and restore the files afterwards | Accepted |
| [0005](0005-cap-lints-with-a-compiler-wrapper.md) | Cap the lints by running as the compiler wrapper of the workspace | Accepted |
| [0006](0006-compile-in-more-than-one-check-configuration.md) | Compile with the default features and with all features | Accepted |
| [0007](0007-compile-the-doc-tests-without-running-them.md) | Compile the doc tests when a derive they can use is removed, without running them | Accepted |
| [0008](0008-a-new-warning-keeps-a-derive.md) | A derive is used when the workspace compiles without it only with a new warning | Accepted |
| [0009](0009-choose-traits-and-keep-derives.md) | The traits to check are chosen per run, and a comment keeps a derive | Accepted |
| [0010](0010-search-with-clippy.md) | A search can compile with clippy, and then clippy's warnings keep a derive too | Accepted |
| [0011](0011-check-configurations-in-cargo-toml.md) | The check configurations of a workspace can be written in Cargo.toml | Accepted |
| [0012](0012-say-when-code-is-compiled-for-no-checked-platform.md) | Say when code is compiled for no platform that is checked | Accepted |
| [0013](0013-keep-the-originals-on-disk.md) | Keep the originals on disk during a search, and never write over a change by somebody else | Accepted |
| [0014](0014-leave-alone-what-a-compile-cannot-judge.md) | Leave a derive alone when a compile without it can mean something else | Accepted |
| [0015](0015-check-the-derives-of-chosen-packages.md) | A run can check the derives of chosen packages, and still compiles the whole workspace | Accepted |
