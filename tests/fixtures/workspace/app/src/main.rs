//! Closed member that uses the other two.
#![allow(dead_code)]

use std::collections::HashSet;

use fixture_ws_core::Price;
use fixture_ws_shared::Key;

#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    price: Price,
}

fn main() {
    let mut keys = HashSet::new();
    keys.insert(Key(1));
    let a = Order { price: Price(1) };
    let b = Order { price: Price(1) };
    println!("{} {} {}", keys.len(), a == b, fixture_ws_core::describe(&a.price));
}
