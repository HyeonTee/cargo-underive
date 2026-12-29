//! Derives without which the crate compiles, with a warning that was not there (ADR-0008).
#![warn(missing_debug_implementations)]

/// `order.clone()` on a `&Order` compiles without `Clone`: it copies the reference, and
/// the compiler warns that the call does nothing. `Debug` is used by nothing.
#[derive(Debug, Clone)]
struct Order {
    id: u32,
}

/// Nothing compares two rows, and only the derived `PartialEq` reads `name`. Without it
/// the compiler warns that the field is never read. `Debug` does not count as a read, and
/// `Default` reads nothing.
#[derive(Debug, PartialEq, Default)]
struct Row {
    id: u32,
    name: String,
}

/// The crate asks for `Debug` on its public types. `Clone` is used by nothing.
#[derive(Debug, Clone)]
pub struct Shown {
    pub x: u8,
}

/// `spare` is never read, with or without `Clone`: a warning that was there before is not
/// a reason to keep anything.
#[derive(Clone)]
struct Stale {
    used: u8,
    spare: u8,
}

/// Nothing asks for the default mode, and only the derived `Default` builds `Fast`. Without
/// it the compiler warns that the variant is never constructed. `Hash` builds nothing.
#[derive(Default, Hash)]
enum Mode {
    #[default]
    Fast,
    Slow,
}

pub fn total(ids: &[u32]) -> u32 {
    let orders: Vec<Order> = ids.iter().map(|&id| Order { id }).collect();
    let row = Row {
        id: 1,
        name: String::new(),
    };
    let stale = Stale { used: 2, spare: 3 };
    let mode = Mode::Slow;
    let sum: u32 = orders.iter().map(|order| order.clone()).map(|order| order.id).sum();
    sum + row.id + u32::from(stale.used) + u32::from(matches!(mode, Mode::Fast))
}
