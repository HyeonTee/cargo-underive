//! A file that is only part of the crate with the feature on.

#[derive(Clone, Hash, PartialEq, Eq)]
pub struct Inner(pub u8);

pub fn same(a: &Inner, b: &Inner) -> bool {
    a == b
}
