//! Declared by the library and by the binary, so it is part of the library too.

#[derive(Debug, Clone, PartialEq)]
pub struct Shared(pub u8);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Local(pub u8);

pub fn same(a: &Shared, b: &Shared) -> bool {
    Local(a.0) == Local(b.0)
}
