# ADR-0013: Keep the originals on disk during a search, and never write over a change by somebody else

- Status: Accepted
- Date: 2026-12-30

## Context

The search edits the source files in place and puts them back (ADR-0004). Up to 0.9.1 the original content was in memory only, and nothing looked at a file before writing it.

- After a kill that cannot be caught (SIGKILL, the system running out of memory, power loss), the files stayed without their derives. A clean git tree made that recoverable. With `--allow-dirty` the removed derives were mixed with uncommitted work, and the next run took the files as they were and said nothing.
- A file that the user saved while a search ran was written over at the next round or at the end, also in a run that only reports. That work was in no commit.
- `--fix` removes unused imports after the search and compiles to see that this was right. An interrupt in that compile left the imports removed without an answer, in a workspace that may not compile.

## Decision

Every write to a source file goes through one place (`src/files.rs`), which knows what it wrote last.

- **The journal.** Before source files are written, their original content, what is on disk now and what is about to be written are saved in `<target directory>/cargo-underive/<hash of the workspace root>/journal.json`. It is written under another name, flushed to the disk and renamed, so there is a whole journal at every moment. It is removed when the files are back, or when `--fix` is done.
- **The lock.** A run locks a file next to the journal before its first write, and holds the lock until it ends. The system releases it however the process ends. So a journal without a lock is from a run that was killed, and a second run on the same workspace is refused while the first one edits. It waits half a second for the lock first: a process that is just being started has a copy of it for a moment, also after the run that held it has ended. Where the file system has no locks, the run goes on without one, as cargo does.
- **The next run** looks for a journal before it reads the source, puts the files back, names them in a warning, and goes on. It does so after a killed `--fix` as well.
- **Somebody else's change.** Before any file is written, every file the run has edited is compared with what was last written to it. If one differs, the run stops with an error. The others are put back. The changed file is left as it is, its content from before the run is saved next to the journal, and the message names that copy. The same holds for a file that was changed after a kill.
- **The import cleanup** goes back to the files as the search left them when it ends in an error or is interrupted.
- The rule of the clean tree covers the members that are outside the workspace root. git is asked in the directory of each.

## Alternatives considered

- **Recognise our own edits without a journal**, by removing derives from the committed version and comparing: it needs git, and says nothing about uncommitted work.
- **Merge the user's change with the original content**: it would mostly work, and would be a guess about a file that is only on the user's disk.
- **A process id in the journal in place of a lock**: ids are used again, and after a restart they mean nothing.
- **Write each source file under another name and rename it**: no file is ever half written, but a rename drops hard links and the attributes of the file, for each file in each round. An empty file is recognised as ours instead.
- **Keep the journal outside the target directory**: it would be in the way of git, or in a place that nobody cleans.

## Consequences

- A killed run costs one more run. Nobody has to know what the search does to the files.
- `cargo clean`, or another target directory, between the kill and the next run loses the journal. The clean tree is then what is left, as before.
- After a kill, the next run also undoes the edits when they have been committed in the meantime. It names the files, and git shows the difference.
- A build script that writes `.rs` files under the source directory again while the workspace is compiled counts as somebody else. The run stops, where before it went on with an answer about files that it had not edited.
- Between the comparison and the write there is a moment in which a change can still be lost.
- The journal is flushed to the disk once in each round that edits files, which takes a few milliseconds.
