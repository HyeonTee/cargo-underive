//! Two types with the same name. A compiler error calls both of them `Wire`.
#![allow(dead_code)]

mod a;
mod b;

pub fn uses() -> u8 {
    let wire = a::Wire { x: 1 };
    let copy = wire.clone();
    let other = b::Wire { y: 2 };
    wire.x + copy.x + other.y
}
