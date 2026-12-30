# Working on cargo-underive

How the project is developed, tested and released. The reasons behind the design are in [`docs/adr/`](docs/adr/README.md), the vocabulary is in [`CONTEXT.md`](CONTEXT.md), and what is left to do is in the [issues](https://github.com/HyeonTee/cargo-underive/issues).

## Layout

| Path | What it holds |
|---|---|
| `src/scan.rs` | Finds the derives in a source file, with their byte ranges |
| `src/edit.rs` | Removes derives from a source text, by byte range |
| `src/check.rs` | Runs `cargo check` and reads its JSON output; compiles the doc tests (ADR-0007) |
| `src/attribute.rs` | Reads a compiler error as "this type needs this trait" |
| `src/workspace.rs` | The workspace's files, the candidates, and the files on disk during a search |
| `src/files.rs` | Every write to a source file: the journal, the lock, and putting files back (ADR-0013) |
| `src/configure.rs` | Chooses the check configurations and compiles the unchanged workspace |
| `src/solve.rs` | The search |
| `src/imports.rs` | Removes the imports that `--fix` leaves unused |
| `src/report.rs` | The text and JSON output |
| `src/main.rs` | The command line, the compiler-wrapper mode (ADR-0005) and the stand-in for a doc test (ADR-0007) |
| `tests/cli.rs` | Runs the built binary on copies of the fixtures |
| `tests/fixtures/` | Small packages with a known answer; see its [README](tests/fixtures/README.md) |
| `tests/diagnostics/` | Recorded compiler errors that `attribute` is tested against |
| `tools/underive_proto.py` | The first prototype, kept as an independent check of the fixtures |

## Checks

The compiler is pinned in `rust-toolchain.toml`. Before a change is pushed, all of this passes:

```text
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
python3 tools/underive_proto.py oracle tests/fixtures/*/
```

The search reads compiler errors, and their wording differs between compiler versions, which changes the path a search takes. So the tests also run with the oldest supported compiler (`rust-version` in `Cargo.toml`) and with the next ones:

```text
RUSTUP_TOOLCHAIN=1.89.0 cargo test --locked
RUSTUP_TOOLCHAIN=beta cargo test --locked
RUSTUP_TOOLCHAIN=nightly cargo test --locked
```

CI runs the same, and on macOS and Windows. CI sets no `RUSTFLAGS`, on purpose: the fixtures are compiled by the tests and must see the flags a user would have.

Two more checks are worth the time after a change to the search:

- Run the release binary on this repository (`cargo underive`). It should find nothing.
- Run it with `--fix` on a real workspace with a few hundred derives, then run that workspace's tests, then run it again. The second run should find nothing.

The oracle prints `search misses:` lines for some fixtures. Those are about the prototype's own search, which is weaker than the real one, and are not failures. A fixture fails when its line starts with `FAIL`.

## Adding a fixture

1. Make `tests/fixtures/<name>/` with a `Cargo.toml` that has its own empty `[workspace]` table, and the sources.
2. Write `unused.txt` by hand: one line per unused derive, as `path Type Trait`.
3. If it tests editing, add `fixed/` with the files as they must be after `--fix`.
4. Run the oracle on it. It removes the listed derives and expects a compile, then removes every other candidate on its own and expects a failure. A compile there is `cargo check` without a warning that the fixture does not have as it is, and the doc tests when the fixture has any.
5. Add it to the `fixtures!` list in `src/solve.rs` and raise the count in the test next to it, and add a row to `tests/fixtures/README.md`.

If the candidate rules changed, the prototype has to learn the new rule too (`candidates` and `closed_crate` in `tools/underive_proto.py`), or the oracle will disagree.

## An error the search cannot read

`cargo underive --verbose` prints the errors of a round that had to guess. To make the search read one:

1. Reproduce it in a fixture, or in a test in `src/attribute.rs` with the diagnostic's message, children and span labels.
2. Add the message shape to `attribute` when it names the type and the trait for certain, and to `attribute_loosely` when it is a likely reading.
3. A wrong reading costs compiles or keeps an unused derive. It can never report a used one (ADR-0002).

## Releasing

1. Set the version in `Cargo.toml`, and run `cargo update -p cargo-underive --offline` so that `Cargo.lock` follows.
2. Rename the `Unreleased` section of `CHANGELOG.md` to the version and the date.
3. Run the checks, and `cargo publish --dry-run --locked`.
4. Push to `main` and wait for CI.
5. Push the tag `vX.Y.Z` on that commit. `.github/workflows/release.yml` checks that the tag matches the version, runs the tests and publishes to crates.io through Trusted Publishing; the repository holds no token. It then makes the GitHub release of the tag, with the changelog of the version as its text, and attaches a binary for each platform. When GitHub gives a job for a binary no runner and cancels it, the workflow starts itself again for the tag, twice at most. If a binary fails, the crate is published all the same: run the workflow by hand with the tag (`gh workflow run release.yml -f tag=vX.Y.Z`), which publishes nothing and makes the release and the binaries again.
6. Install the published version somewhere temporary and run it once: `cargo install cargo-underive --version X.Y.Z --locked --root <dir>`.

A published version cannot be replaced, and a tag for a version that is already on crates.io makes the release workflow fail.

## Things that have gone wrong before

- **A stale binary after `cargo publish`.** `cargo publish`, also with `--dry-run`, builds a copy of the package under `target/package/` in the same target directory. cargo gives that copy the same unit hashes, so the next `cargo build` can call the binary fresh although the sources changed. Delete `target/package` after a dry run.
- **Two copies of a workspace with one target directory.** For the same reason, cargo does not recompile the second copy. Every copy of a fixture gets a target directory of its own (`testutil::copy_of`, and the copies of `tests/cli.rs` in the system's temporary directory).
- **An edit cargo does not notice.** cargo compares modification times, and an edit right after a compile can carry the same second. `workspace::run_after_edit` writes the files again a second later when cargo calls an edited package fresh. It only expects a rebuild from a check configuration that compiles the edited file; a file behind a feature is rightly fresh without the feature.
- **A search path that only another compiler takes.** A round that writes only such a file showed up with beta and nightly and not with the pinned compiler. Run the other compilers locally before pushing a change to the search.
- **The test of `--target` passing without running.** `a_target_shows_the_uses_of_another_platform` in `tests/cli.rs` needs a second target and returns early without one. CI installs `x86_64-pc-windows-gnu` in the `Lint, test, package` job only. Locally: `rustup target add x86_64-pc-windows-gnu`.
- **The macOS job cancelled before it starts.** GitHub sometimes has no macOS runner to give, and cancels the job after fifteen minutes in the queue, which marks the whole run as failed. The job has no steps then. Rerun it (`gh run rerun <id> --failed`); it is not about the code.
- **Windows paths.** `workspace::resolved` strips the `\\?\` prefix that `canonicalize` adds, because cargo prints paths without it. Tests compare paths with `/`, and `.gitattributes` keeps the fixtures' line endings as LF.
