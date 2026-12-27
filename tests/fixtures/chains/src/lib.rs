//! A derive that is used only because another derive needs it.
#![allow(dead_code)]

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leaf(u8);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mid {
    leaf: Leaf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Top {
    mid: Mid,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(u8);

#[derive(Clone, Copy)]
pub union Raw {
    a: u8,
    b: i8,
}

pub fn uses(top: &Top, mut keys: Vec<Key>) -> (Top, bool, u8) {
    // `Top: Clone` needs `Mid: Clone`, which needs `Leaf: Clone`.
    let cloned = top.clone();
    // `Mid: Copy` needs `Mid: Clone` and `Leaf: Copy`.
    let mid = top.mid;
    let again = mid;
    // `Mid: PartialEq` needs `Leaf: PartialEq`. Nothing compares a `Top`.
    let same = mid == again;
    // `Key: Ord` needs `PartialOrd` and `Eq`, and `Eq` needs `PartialEq`.
    keys.sort();
    (cloned, same, keys.len() as u8)
}
