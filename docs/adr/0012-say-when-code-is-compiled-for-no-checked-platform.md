# ADR-0012: Say when code is compiled for no platform that is checked

- Status: Proposed
- Date: 2026-12-29

## Context

A compile only answers for the code it compiled (ADR-0006). Code under `#[cfg(windows)]` is left out of a compile on Linux, and a derive that only it uses is reported as unused. `--fix` then removes the derive and breaks the build for Windows.

The platforms to compile for can be named with `--target`, and since ADR-0011 in `Cargo.toml`. Nothing said that a workspace needs them. In `just`, a run on macOS reports 44 derives, and one of them is `PartialEq` on a type that only code for Windows compares. With a Windows target added the run reports 43.

ADR-0011 left open whether to say so.

## Decision

After the unchanged workspace is compiled, the run warns when the source has code that none of the check configurations compiles because of the platform:

```text
warning: 13 places are compiled for no platform that is checked, so a derive that only that code uses is reported as unused:
    src/clean.rs:146  #[cfg(windows)]
    tests/lib.rs:169  #[cfg(target_os = "linux")]
    tests/lib.rs:216  #[cfg(target_family = "windows")]
  name the platforms with `--target`, or as `targets` in the `underive` table of Cargo.toml
```

- A place is a `#[cfg(...)]` attribute, on anything, in a file that the unchanged workspace compiled, whose condition asks something of the platform: `unix`, `windows`, or a name that starts with `target_`.
- What a platform sets is what `rustc --print cfg` says for it: once for the platform the run is on, and once for each target.
- A place is counted when its condition is false on every one of them whatever the features are. `all(windows, feature = "x")` is false on Linux. `any(windows, feature = "x")` is not decided by the platform, and is not counted.
- `target_feature` is not read: the flags of a build change it.
- The warning shows the first place of each condition, three conditions at most, and is printed also with `--quiet`. It does not change the exit code or the report.

## Alternatives considered

- **Add the missing platforms on its own**: the run cannot compile for a target that is not installed, and installing one is not its place. Which targets a project supports is also not in the source: `not(unix)` is true on many.
- **Keep every derive that such code could use**: the code is not compiled, so what it uses is not known. Keeping every derive on every type it names would need name resolution, which the tool leaves to the compiler (ADR-0001).
- **Refuse `--fix` while there is such code**: nearly every project that was measured has some, and many places are stubs that use no derive. The warning says what the report cannot answer for, and the choice stays with the user.
- **Count only the conditions that some installed target would satisfy**: it would be quiet about code for a platform that is not installed, which is the case where the answer is most likely wrong.

## Consequences

- A run on one platform says that its report is not the whole answer, and names the places and the remedy.
- On four projects, a run on macOS alone warned about 2 to 31 places. With one Windows target added it was 0 to 7, the rest being code for Linux alone and for other systems.
- A workspace with code for a platform it cannot install keeps getting the warning. There is no way to turn it off.
- A `#[cfg]` that a macro writes is not seen, as with `cfg_if!`, and neither is `cfg_attr`. Such code is still left out without a word.
- A workspace that sets `build.target` in cargo's configuration is compiled for that target, and the warning is worked out for the platform the run is on.
- The run asks the compiler once for each platform, which takes a few milliseconds.

## Open questions

- Whether a workspace should be able to say that a platform is left out on purpose.
- Whether the JSON should carry the places.
