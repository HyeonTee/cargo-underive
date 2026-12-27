# cargo-underive

Find derives that nothing uses, and remove them.

> **Status: design.** Nothing is implemented yet. The decisions so far are in [`docs/adr/`](docs/adr/README.md) and the vocabulary is in [`CONTEXT.md`](CONTEXT.md).

The compiler warns about a function that is never called, but not about a trait implementation that is never used. A `#[derive(Hash)]` that was needed once stays after the code that needed it is gone. Those leftover derives cost compile time, and they get in the way: a new field cannot be added to a type that derives `Hash` unless the field's type is `Hash` too, even when nothing hashes the type any more.

`cargo underive` reports the derives a workspace can do without.

```text
src/model.rs:12  struct Order     Hash, PartialOrd, Ord   unused
src/model.rs:40  enum Status      Serialize               unused
src/config.rs:8  struct Settings  Clone                   unused

37 of 214 derives can be removed
```

## Planned scope of 0.1

- The standard derives (`Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Default`) and serde's `Serialize` and `Deserialize`.
- A report by default. `--fix` removes the unused derives.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
