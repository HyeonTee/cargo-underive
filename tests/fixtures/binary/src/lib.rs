//! A package that can be published and has a library and a binary. The library's `pub`
//! types may have users elsewhere and are left alone. The files that only the binary is
//! built from have no users outside the package (ADR-0003).
#![allow(dead_code)]

pub mod shared;

#[derive(Debug, Clone)]
pub struct Exported {
    pub a: u8,
}

#[derive(Debug, Clone)]
struct Internal {
    a: u8,
}

pub fn uses() -> u8 {
    let internal = Internal { a: 1 };
    internal.clone().a
}
