# ADR-0008: A derive is used when the workspace compiles without it only with a new warning

- Status: Accepted
- Date: 2026-12-29

## Context

While it compiles, the lints of the workspace's crates are capped at warnings (ADR-0005), so that the import a removed derive leaves unused does not stop a workspace where warnings are errors. The cap is not selective. Any other lint that starts to fire once a derive is gone was let through as well, the derive was reported as unused, and `--fix` left a workspace that warns where it did not. With `-D warnings` in CI, that workspace no longer passes.

Three kinds of warning were found this way:

- `noop_method_call`: `order.clone()` on a `&Order` compiles without `Clone`. It then copies the reference, and the compiler warns that the call does nothing. The call was a use of the derive.
- `dead_code`: a derived `PartialEq`, `Hash` or `Serialize` reads every field. When it was the only reader of a field, the compiler warns that the field is never read once the derive is gone. In `just`, one such field is behind 15 of the 59 derives that were reported.
- A lint the workspace turned on, such as `missing_debug_implementations`: the workspace has said that it wants the derive.

The glossary called a derive used when the workspace does not compile without it. For a workspace that holds itself to its lints, that was too narrow.

## Decision

A round succeeds only when it compiles without a warning that the unchanged workspace does not have.

- The warnings of the unchanged workspace are counted in each check configuration, by file, lint and message. Line numbers are left out, since they move when derives are removed.
- A configuration that compiles with more warnings of a kind than that count fails the round. The warnings beyond the count take the place of the errors: they are read to decide what to restore, and a round that cannot read them guesses or bisects (ADR-0002).
- Unused imports are not counted. `--fix` removes the ones that removed derives leave (ADR-0005).
- Only lints are counted, at the levels the workspace gives them. A lint that is allowed says nothing, so a workspace that allows dead code loses the derive.
- A warning about a use is read as an error is. A warning about a type is read from where it is: the type is the one its span is on, and the trait is the one it names. A warning about dead code names no trait, and stands for the derives whose code can be behind it:
  - a field that is never read: the derives that read fields, `PartialEq`, `PartialOrd`, `Hash` and `Serialize`;
  - a variant that is never constructed: the derives that build the type, `Default` and `Deserialize`;
  - anything else, such as a struct that is never constructed: all six, since the compilers do not agree on what builds a struct.
- A derive that was restored for a warning is used, and is listed apart from the result with the warning: "kept because the compiler warns without it". It does not count as unused and does not change the exit code. In the JSON it is in `kept_for_warnings`.
- The doc tests (ADR-0007) are compiled after this, and their warnings are not looked at.

## Alternatives considered

- **Report them as unused and let `--fix` leave the warnings**: what it did. The report is right about compiling and the workspace's CI fails.
- **Report them as unused and have `--fix` skip them**: the report and the fix would disagree, and the exit code of a report could never become 0 in CI.
- **Apply what the compiler proposes**: remove the redundant `.clone()` call, delete the field that is never read. The first is a small edit, the second a decision about the program. Both go beyond derives, and the listing gives the user what is needed to do it by hand.
- **Leave a lint out when it is about dead code**: the unused derive would be reported, and the new warning is true. But the workspace would warn after `--fix`, and that is the property this decision is about.
- **Compare warnings by position**: the same warning has another line once a derive above it is gone.
- **Run clippy as well**: many workspaces hold themselves to clippy in CI, and clippy has lints of this kind (`wrong_self_convention` once `Copy` is gone, `new_without_default`). It means compiling with `cargo clippy`, which takes the place of the compiler wrapper that ADR-0005 uses, and it needs clippy to be installed. Left open.

## Consequences

- After `--fix`, the compiler warns about what it warned about before and nothing else, apart from an import that cannot be removed because another target still uses it.
- Fewer derives are reported where they were only removable with a warning: 44 where it was 59 in `just`, 158 where it was 161 in `ripgrep`, and the same as before in `fd`, `tokei`, `hyperfine` and `hoga`.
- The list of kept derives points at code the compiler would call dead. Removing the field and the derive by hand frees what the derive needed in turn.
- For dead code, every derive of the type that reads fields is restored together, although one of them may be enough to keep the compiler quiet. Which one to keep would be a choice without a reason, and on eight projects no derive was kept that way: the four that were kept for dead code were each the only reader.
- Up to 0.9.0 a field that is never read also kept `Default` and `Deserialize`, and a variant that is never constructed also kept the derives that read fields. Those were reported as used, with a warning they have nothing to do with.
- A workspace with many warnings is searched as before: only what is beyond its own count matters.
- A use that changes meaning without a warning is still not seen. `wrapper.clone()` on a type that derefs to another calls the other type's `clone` once the wrapper's is gone, and nothing warns.
- A warning of clippy that appears after `--fix` is not prevented.

## Open questions

- Whether to offer the search under clippy (`--clippy`), and whether it should be the default when the workspace is known to use it.
