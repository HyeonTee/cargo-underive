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
  to check that code, name a target with `--target` or as `targets` in the `underive` table of Cargo.toml;
  to leave it out on purpose, name one with `--skip-target` or as `skip-targets` there
```

- A place is a condition in a file that the unchanged workspace compiled, which asks something of the platform: `unix`, `windows`, or a name that starts with `target_`. It is one of:
  - a `#[cfg(...)]` attribute, on anything;
  - a `#[cfg_attr(..., path = "...")]`, which names the file of a module. Any other `cfg_attr` leaves no code out;
  - a branch of `cfg_if!` or an arm of `cfg_select!`, which is compiled where its condition holds and none before it does.
- What a platform sets is what `rustc --print cfg` says for it: once for the platform the run is on, and once for each target.
- A place is counted when its condition is false on every one of them whatever the features are. `all(windows, feature = "x")` is false on Linux. `any(windows, feature = "x")` is not decided by the platform, and is not counted.
- `target_feature` is not read: the flags of a build change it.
- The warning shows the first place of each condition, three conditions at most, and is printed also with `--quiet`. It does not change the exit code or the report. The JSON has every place, in `left_out_for_platform`.
- A **skipped target** says that the code for a platform is left out on purpose: `--skip-target x86_64-unknown-freebsd`, or `skip-targets` in the table. A place whose condition can hold on a skipped target is not warned about, and the run says how many there are. Nothing is compiled for a skipped target, so it need not be installed. One that the compiler does not know is an error.

## Alternatives considered

- **Add the missing platforms on its own**: the run cannot compile for a target that is not installed, and installing one is not its place. Which targets a project supports is also not in the source: `not(unix)` is true on many.
- **Keep every derive that such code could use**: the code is not compiled, so what it uses is not known. Keeping every derive on every type it names would need name resolution, which the tool leaves to the compiler (ADR-0001).
- **Refuse `--fix` while there is such code**: nearly every project that was measured has some, and many places are stubs that use no derive. The warning says what the report cannot answer for, and the choice stays with the user.
- **Count only the conditions that some installed target would satisfy**: it would be quiet about code for a platform that is not installed, which is the case where the answer is most likely wrong.
- **A switch that turns the warning off**: code for one more platform, written later, would then be left out without a word. A skipped target ends the warning for the code of that platform and no other.
- **Name the conditions to leave out, as they are written**: `skip-cfg = ['target_os = "freebsd"']` has to be kept in step with every way the source writes the condition. A target answers for all of them, and is what a project already names its platforms by.

## Consequences

- A run on one platform says that its report is not the whole answer, and names the places and the remedy.
- On four projects, a run on macOS alone warned about 2 to 31 places. With one Windows target added it was 0 to 7, the rest being code for Linux alone and for other systems. In `fd`, skipping a Linux and a FreeBSD target ends the warning.
- A workspace with code for a platform it cannot compile for names it once, and is warned again only when code for another platform is written.
- A `#[cfg]` that another macro writes is not seen. Such code is still left out without a word.
- A workspace that sets `build.target` in cargo's configuration is compiled for that target, and the warning is worked out for the platform the run is on.
- The run asks the compiler once for each platform, which takes a few milliseconds.
- The table has seven keys.

## Open questions

- Whether the places should be weighed, so that a stub that names no type with a derive is not counted.
