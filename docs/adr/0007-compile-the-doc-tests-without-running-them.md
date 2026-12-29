# ADR-0007: Compile the doc tests when a derive they can use is removed, without running them

- Status: Proposed
- Date: 2026-12-29

## Context

The search (ADR-0001) calls a derive unused when the workspace compiles without it, and it compiles with `cargo check --workspace --all-targets`. That command does not compile doc tests. A derive that only a doc test uses was reported as unused, and `--fix` then left a workspace whose `cargo test` fails. The README promised that a derive that is used is never reported, so this was a wrong report and not a limit of scope.

Which derives a doc test can use is narrow. A doc test is compiled as a crate of its own that depends on the library, so it sees what any other crate sees: the `pub` types of a library target. Those are candidates only in a closed crate (ADR-0003). In a published library no candidate is public, and a binary has no doc tests.

cargo has no command that compiles doc tests and stops there. `cargo test --doc --no-run` is refused, and rustdoc's `--no-run` is unstable. `cargo test --doc` compiles and runs them.

Compiling doc tests costs more than a check: the libraries they link with are built in full, where `cargo check` only writes metadata.

## Decision

A round succeeds only when the doc tests compile too, and they are compiled only where that can change the answer.

- A candidate is in reach of the doc tests when it is on a type declared `pub` in a file of a library target. When no candidate is in reach, doc tests are never compiled and a run costs what it did before.
- Otherwise the doc tests of the unchanged workspace are compiled once before the search, in every check configuration for the platform cargo runs on. For another platform (`--target`) cargo does not compile doc tests, so those configurations are left out.
- In a round, the doc tests are compiled after every check configuration has compiled, and only when a removed candidate is in reach. Their errors are read like the compiler's own (ADR-0002), and a round that fails there restores, guesses or bisects as any other.
- They are compiled with `cargo test --doc --workspace --no-fail-fast`, and not run: the cargo-underive binary is set as the runner of the host platform (`target.<host>.runner`, passed with `--config`), so cargo hands it each test executable and it exits without starting it. cargo 1.89, 1.92 and 1.103 pass the runner to doc tests. A cargo that does not runs them.
- Whether the doc tests compiled is read from their output and not from the exit code. A doc test that does not compile prints the compiler's errors and `Couldn't compile the test.`. A doc test that compiles can still be listed as failed: one marked `should_panic` fails when it is not run, and one that is run can fail on its own. Neither says anything about a derive.
- As a guard, the summary lines of the test harnesses (how many passed and failed) must be the same as before the search. When they differ and no error was read, the round counts as failed with an error that names nothing.
- If the doc tests of the unchanged workspace do not compile, the candidates in reach are left alone, with a warning. The rest is searched as before.
- Before the doc tests are compiled, the files written since the last time are written again, at least a second after that time. cargo decides by modification time what to build again. For a check, cargo's answer is compared with the packages that were edited; which libraries the build for the doc tests has to compile again is less simple to tell, so the files get a newer time instead.

## Alternatives considered

- **Run the doc tests**: `cargo test --doc` as it is, with no runner. It needs nothing special from cargo. But a tool that looks for unused derives would run the user's code: tests that are slow, that need a network or a database, or that fail now and then. A test that fails for its own reasons would make a derive look used.
- **rustdoc's `--no-run`**: it does exactly this, and it is unstable. Asking for nightly, or setting `RUSTC_BOOTSTRAP`, is not acceptable for a tool people run on their stable toolchain.
- **Compile the doc tests in every round**: simpler, and a full build of the libraries for each round, on every workspace, to answer a question that is settled by the last round in almost every run.
- **Compile them once after the search, as a final check**: when they fail, derives have to be restored, and restoring a derive can break the check that had passed: a derived `Clone` needs `Clone` on the fields. The search would have to start again, which is what making them part of a round does without a second mechanism.
- **Leave the candidates in reach alone**: no doc test is compiled, and nothing is found on public types in a workspace of unpublished crates, which is where most of the types are public (ADR-0003).
- **Read the doc tests and look for the type's name**: a doc test uses a derive without naming the type (`make().clone()`), so this cannot be made sound.
- **Skip the doc tests when the workspace has none**: it would save the build. Whether a workspace has doc tests cannot be told cheaply: an indented block in a doc comment is one, and so is a code block in a README that the crate includes. With the runner in place, rustdoc does not list the doc tests it merged into one program either.

## Consequences

- A derive that only a doc test uses is no longer reported. The README's promise holds for doc tests.
- A workspace with public types in unpublished libraries pays two builds of its libraries and doc tests on top of the checks: one before the search and one for the round that compiles. On a workspace of seven such crates that was two seconds once the libraries had been built, and twelve the first time. A published library and a package of binaries pay nothing.
- A search that has to bisect over derives in reach compiles the doc tests once for each of its compiles that passes the check.
- The errors of a doc test are read from text, since rustdoc prints them that way whatever format cargo asks for. They carry no spans, so two types with one name are not told apart there, and both are restored.
- The runner is set for the platform `cargo -vV` names as its host. When cargo does not use it there, or compiles for another platform because `build.target` says so, the doc tests are run. The answer is the same; the user's doc tests run.
- A use that sits in a doc test of code under a platform condition, or in a doc test that is `ignore`d, is not seen. An ignored doc test is not compiled by `cargo test` either.

## Open questions

- A flag to leave the doc tests out (`--no-doc-tests`), for a workspace that has none and does not want to pay for the build. It would bring back the wrong report for whoever uses it on a workspace that does have them.
