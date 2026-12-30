# Fixtures

Each directory is a small Cargo package or workspace with a known answer. They are the test data for every part of cargo-underive.

| File | Meaning |
|---|---|
| `unused.txt` | The unused derives, one per line: the file (relative to the fixture), the type and the trait. Every other candidate is used. |
| `fixed/` | The source files as they must be after `--fix`, for the fixtures that test editing. |

`unused.txt` is written by hand and checked by `tools/underive_proto.py oracle`, which does not read compiler errors: it removes the listed derives and expects the fixture to compile, then removes each remaining candidate on its own and expects it not to.

| Fixture | What it covers |
|---|---|
| `basic` | Uses through a method call, a bound, a formatting string and a collection |
| `chains` | A derive used only because another derive needs it; a union |
| `copy` | `Copy`, including an error that does not name the type; a `Clone` whose absence shows as a reference where the value belongs |
| `helpers` | `#[default]` goes with `Default` |
| `serde` | `Serialize`, `Deserialize` and `#[serde(...)]` on types and fields |
| `same-name` | Two types with one name, told apart by the file the error shows (ADR-0002) |
| `names-apart` | Types with one name where the error shows no defining file: told apart by how near they are to the error (ADR-0002) |
| `generic` | Type and lifetime parameters, and a type parameter with a default, which an error leaves out |
| `visibility` | A publishable crate: `pub` types are not candidates (ADR-0003) |
| `workspace` | Three members, one publishable, with uses across crates |
| `targets` | Uses only in unit tests, integration tests and examples |
| `formatting` | Multi-line, repeated, indented and same-line derive attributes |
| `not-candidates` | Derives in macros and behind `cfg_attr`; derive-like text in comments and strings |
| `binary` | A package with a library and a binary: `pub` types in the files that only the binary is built from (ADR-0003) |
| `features` | Uses and types behind a feature that is off by default; a file that is only compiled with the feature (ADR-0006) |
| `imports` | Imports left unused by a removed derive, in a crate where warnings are errors (ADR-0005). It compiles only with the lints capped |
| `third-party` | A derive that is out of scope and what it needs |
| `warnings` | Derives without which the crate compiles with a new warning: a clone of a reference, a field only a derive reads, a variant only a derive builds, a lint the crate turned on; a warning that was there before (ADR-0008) |
| `clippy` | Derives without which only clippy warns (a method that takes `self`, `Eq` next to `PartialEq`, an argument by value): unused here, and kept by a search with `--clippy` (ADR-0010) |
| `other-answers` | Derives whose removal compiles and means something else, which are not candidates: on a type that implements `Deref`, and next to a derive that may read `#[serde(...)]` (ADR-0014) |
| `doc-tests` | Derives that only a doc test uses; doc tests that are not run, ignored, or fail when they are not run (ADR-0007) |
