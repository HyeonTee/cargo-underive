# ADR-0004: Search in the working tree and restore the files afterwards

- Status: Accepted
- Date: 2026-12-27

## Context

The search (ADR-0001) compiles the workspace with derives removed, so the changed source has to exist as files somewhere `cargo` can build. The default command only reports; a user who asks for a report does not expect their files to change.

## Decision

The search edits the source files of the working tree in place, and puts them back.

- Before the first edit, cargo-underive keeps the original content of every file it is going to touch, in memory and on disk (ADR-0013).
- Without `--fix`, it writes the original content back when the search ends, whether it ended normally, with an error, with a panic or with Ctrl-C. After a report-only run the working tree is byte-for-byte what it was. A file that somebody else changed in the meantime is left alone (ADR-0013).
- With `--fix`, it leaves the files as they are at the end of the search, with the unused derives removed.
- It refuses to start when the git working tree has uncommitted changes, unless `--allow-dirty` is given. This is the rule `cargo fix` uses, for the same reason: if something goes wrong, `git checkout` restores everything.
- Edits are made on the original text by byte range. The files are never re-printed from a syntax tree, so formatting and comments outside the removed text do not change.

## Alternatives considered

- **Copy the workspace to a temporary directory and search there**: the user's files are never touched. But path dependencies outside the workspace, build scripts that look at the directory layout, and a `target` directory that has to be rebuilt from nothing make it slow and fragile. Sharing the `target` directory between the copy and the original defeats cargo's fingerprints.
- **A compiler wrapper (`RUSTC_WRAPPER`) that feeds changed source to rustc**: nothing on disk changes. rustc reads files by path, so this means intercepting file loading, which needs compiler internals (rejected in ADR-0001).
- **Re-print files from the `syn` tree**: simpler than tracking byte ranges, but it rewrites the formatting of the whole file and drops comments.

## Consequences

- While a report-only run is in progress, the files on disk are temporarily different. An editor or a file watcher that is open on the workspace sees them change and change back. The documentation says so.
- If the process is killed in a way it cannot catch (SIGKILL, power loss), the files stay in their edited state until the next run puts them back (ADR-0013).
- Because the first compile after the search sees the original content again, cargo's incremental cache stays valid for the user's next build.
