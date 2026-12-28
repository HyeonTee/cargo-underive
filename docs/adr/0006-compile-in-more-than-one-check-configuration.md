# ADR-0006: Compile with the default features and with all features

- Status: Accepted
- Date: 2026-12-28

## Context

A compile only answers for the code it compiled. In 0.1.0 the workspace was compiled once, with the default features, and that had two costs.

- A type under `#[cfg(feature = "x")]` was never a candidate, because that one compile may have left it out.
- A use under `#[cfg(feature = "x")]` of a type without a condition was not seen when `x` is off by default. `Clone` on that type was then reported as unused, and removing it broke the build of everyone who turns `x` on. This is the one place where a report could be wrong about code the compiler does check.

The glossary already says that a derive is unused only if it is unused in every check configuration. There was only ever one.

## Decision

The search compiles in a list of check configurations, and a round succeeds only when every one of them compiles.

- The default features are always one configuration.
- When a member of the workspace declares features, `--all-features` is a second one, without being asked for.
- `--features <LIST>` and `--no-default-features` each add one more. `--features` may be repeated.
- The unchanged workspace must compile in the default configuration and in every configuration the user asked for; otherwise the run stops. If it does not compile with all features, which happens when features exclude each other, that configuration is left out with a warning.
- A type whose conditions are only features, joined by `all` and `any`, is a candidate once the workspace compiled with all features. A type under any other condition (`not(...)`, a platform, a custom `cfg`) is still not a candidate.
- A file counts as compiled when it was part of a target in at least one configuration.
- A round stops at the first configuration that fails. Its errors decide what to restore.
- `--target <TRIPLE>` adds the default features, and all features when the workspace has any, compiled for that platform. It may be repeated. Nothing is compiled for another platform without being asked: the target's standard library has to be installed, and a crate with C dependencies may not compile for it at all. (Added in 0.4.)
- A type under a platform condition is still not a candidate, also when a target that the condition holds for is compiled. Deciding that needs the `cfg` values of each target.

## Alternatives considered

- **Compile every combination of features**: the number doubles with each feature, and most combinations say nothing new. The uses that only a combination with a feature turned off can see are the remaining gap; `--no-default-features` and `--features` are there for the workspaces that have them.
- **Only the configurations the user names**: the wrong report described above would stay the default behaviour, and most users would not know to ask.
- **Each feature on its own, as `cargo hack --each-feature` does**: one compile per feature for every round. All features together sees the same uses in one compile, except where features exclude each other.
- **Evaluate `cfg` conditions to decide which configuration sees a type**: needed for `not(...)` and for platforms. It means knowing the target's `cfg` values and the feature graph; left for when targets become part of a configuration.

## Consequences

- A workspace with features takes about twice as long. A workspace without them is compiled as before.
- A derive that is only used with a feature turned on is no longer reported.
- A use under `not(feature = "x")` where `x` is on by default is not seen without `--no-default-features`, and a use under a platform condition is not seen without `--target` for a platform it holds on. The README says so.
- Unused-import cleanup (ADR-0005) removes an import only when every configuration that compiles the file warns about it.
