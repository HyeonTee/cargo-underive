//! The shapes a derive attribute can have in the source. `fixed/src/lib.rs` is this file
//! after `--fix`.
#![allow(dead_code)]

#[derive(
    Debug,
    Clone,
    PartialEq,
)]
pub struct MultiLine(u8);

#[derive(Debug)]
#[derive(Clone)]
pub struct TwoAttributes(u8);

/// The docs stay.
#[derive(Debug, Clone)] // and so does this comment
pub struct Trailing(u8);

#[derive(Clone, Debug)] pub struct SameLine(u8);

    #[derive(Debug, Clone, PartialEq)]
    pub struct Indented(u8);

#[derive(Debug,Clone,PartialEq)]
pub struct NoSpaces(u8);

#[derive(Clone)]
#[allow(clippy::len_without_is_empty)]
#[derive(Debug)]
pub struct Sandwich(u8);

pub fn uses() -> u8 {
    let a = MultiLine(1).clone();
    let b = TwoAttributes(1).clone();
    let c = Trailing(1);
    let d = SameLine(1).clone();
    let e = Indented(1).clone();
    let f = NoSpaces(1);
    let g = NoSpaces(1);
    let h = Sandwich(1);
    a.0 + b.0 + c.0 + d.0 + e.0 + u8::from(f == g) + h.0
}
