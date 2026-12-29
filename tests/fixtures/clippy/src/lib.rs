//! A derive that only clippy asks for (ADR-0010). The crate compiles without it, and the
//! compiler has nothing to say, so it is unused here. A search with `--clippy` keeps it.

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

pub fn describe() -> String {
    let label = Label("width");
    format!("{label:?} {} {}", label.0, Px(3).to_u32())
}
