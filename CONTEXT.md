# Glossary

This file fixes the meaning of the words used in cargo-underive's docs and code. cargo-underive finds the derives in a Cargo workspace that nothing uses.

Type names are a direction and are settled when the code is written.

## What is examined

**Derive**:
One trait named in a `#[derive(...)]` attribute on one type. `#[derive(Clone, Hash)]` on `Order` is two derives: (`Order`, `Clone`) and (`Order`, `Hash`).
_Avoid_: derive attribute (that is the whole `#[derive(...)]`), impl

**Helper attribute**:
An attribute that only has meaning while a certain derive is present, such as `#[serde(rename = "n")]` for `Serialize` and `Deserialize`, or `#[default]` for `Default`.
_Avoid_: inert attribute, derive attribute

**Candidate**:
A derive that cargo-underive is allowed to remove. A derive that is out of scope is not a candidate and is never touched: a trait it does not handle, a trait or a package that is not checked in this run, a derive under a keep comment, a public type in a crate that is not closed, a derive that is left alone, or code that no check configuration is known to compile (a file outside every target, or anything under a `#[cfg]` that asks for more than `test` and features).
_Avoid_: target

**Left alone**:
Said of a derive that is not a candidate because a compile without it does not tell whether it is used. It is on a public type of a crate that is not closed, or the compile can succeed and mean something else: a method would be looked up in the type that its type derefs to, or another macro would miss a `#[serde(...)]` attribute.
_Avoid_: skipped, ignored

**Checked trait**:
A handled trait whose derives a run looks at. Every handled trait is checked unless `--skip`, `--only` or the `underive` table of `Cargo.toml` says otherwise.
_Avoid_: enabled trait, active trait

**Checked package**:
A member of the workspace whose derives a run looks at. Every member is checked unless `--package` names some. The others are compiled all the same, since they may use the derives.
_Avoid_: selected package, target

**Keep comment**:
A comment on a derive attribute, `// underive: keep` or `// underive: keep Debug, Clone`, that takes the attribute's derives, or the ones it names, out of the candidates. It is on the line above the attribute or at the end of its last line.
_Avoid_: marker, annotation, ignore comment

**Closed crate**:
A crate whose types are not used from outside the workspace: a package with `publish = false` that no package outside is found to depend on, or a target that is not a library, such as a binary. Its public types are candidates too.
_Avoid_: internal crate, private crate

## Verdicts

**Used derive**:
A candidate without which the workspace does not compile, or compiles only with a warning that it does not have now.
_Avoid_: needed, required

**Unused derive**:
A candidate that can be removed, together with every other unused derive, and the workspace still compiles in every check configuration, with no warning that it does not have now.
_Avoid_: dead derive, redundant derive

**New warning**:
A warning of a compile that the unchanged workspace does not have: there are more of its file, lint and message than before. Unused imports are not counted. The warnings are the compiler's, and clippy's as well when the search compiles with clippy.

**Kept for a warning**:
Said of a used derive that the workspace compiles without, with a new warning. It is listed with the warning, apart from the unused derives.
_Avoid_: suppressed, ignored

## The search

**Check configuration**:
One way of compiling the workspace: a choice of features and the platform to compile for. A derive is unused only if it is unused in all of them. The default features and all features are compiled without being asked for; the command line and the `underive` table of `Cargo.toml` add more.
_Avoid_: profile, build

**Left out for the platform**:
Said of code under a `#[cfg(...)]` that is false on the platform of every check configuration, whatever the features are. No compile answers for it, so the run warns that it is there, unless it is compiled for a skipped target.

**Skipped target**:
A platform whose code is left out on purpose. It is not compiled for and need not be installed; naming it only ends the warning about its code.
_Avoid_: dead code, disabled

**In reach of the doc tests**:
Said of a candidate on a type declared `pub` in a file of a library target. A doc test is a crate of its own, so these are the only derives it can use. The doc tests are compiled only when such a candidate is removed.
_Avoid_: exported, visible

**Round**:
One compile of the workspace with the current set of removed candidates, followed by restoring the candidates its errors point to. The compile is every check configuration, and then the doc tests when a removed candidate is in reach of them.
_Avoid_: iteration, pass

**Restore**:
To put a removed candidate back because a round showed that it is used.
_Avoid_: re-add, revert

**Attribution**:
Reading a compiler error as "this type needs this trait", which names the derive to restore.
_Avoid_: parsing, matching

**Unattributed error**:
A compiler error from which no removed candidate can be named.

**Unclear error**:
A compiler error that names a type by a name that several types with a removed candidate have, when neither the defining file nor how near they are tells which one it means.
_Avoid_: ambiguous error

**Bisection**:
The fallback when a round leaves only unattributed errors: restore half of the removed candidates and compile again, narrowing down which ones are used.
_Avoid_: binary search, fallback (alone)
