# Changelog

Notable changes to cargo-underive. It follows [Semantic Versioning](https://semver.org/); before 1.0, a minor version may change the command line and what is reported.

## Unreleased

- `--fix` removes the imports that the removed derives leave unused. Imports that were unused before are not touched.
- A workspace where warnings are errors (`#![deny(warnings)]`, `-D warnings`) is searched like any other. Before, a derive whose removal left an unused import was kept there as if it were used.

## 0.1.0 (2026-12-28)

The first release.

- `cargo underive` reports the derives a workspace compiles without, and `cargo underive --fix` removes them.
- It handles the standard derives (`Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Default`) and serde's `Serialize` and `Deserialize`, with the `#[serde(...)]` and `#[default]` attributes that belong to them.
- Public types are examined only in crates with `publish = false`.
- Code under a `#[cfg]` other than `#[cfg(test)]`, files outside every target, and derives in macros are left alone.
