//! Derives that only clippy asks for (ADR-0010). The crate compiles without them, and the
//! compiler has nothing to say, so they are unused here. A search with `--clippy` keeps them.
#![warn(clippy::derive_partial_eq_without_eq, clippy::needless_pass_by_value)]

/// `to_u32` takes `self`, which clippy accepts for a type that is `Copy` and warns about
/// for one that is not (`wrong_self_convention`). `Clone` goes or stays with `Copy`.
#[derive(Clone, Copy)]
pub(crate) struct Px(u32);

impl Px {
    pub(crate) fn to_u32(self) -> u32 {
        self.0
    }
}

/// Nothing clones a label, with or without clippy.
#[derive(Debug, Clone)]
struct Label(&'static str);

/// Two units are compared, and nothing needs `Eq`. The crate has turned on the lint that
/// asks for `Eq` on a public type wherever `PartialEq` is derived and `Eq` could be.
#[derive(PartialEq, Eq)]
pub struct Unit(pub u8);

/// `weight` takes a mark by value and does not consume it, which clippy accepts for a type
/// that is `Copy`. `Clone` goes or stays with `Copy`.
#[derive(Clone, Copy)]
struct Mark(u8);

fn weight(mark: Mark) -> u8 {
    mark.0
}

pub fn describe() -> String {
    let label = Label("width");
    let same = Unit(1) == Unit(2);
    format!(
        "{label:?} {} {} {same} {}",
        label.0,
        Px(3).to_u32(),
        weight(Mark(4))
    )
}
