//! Published member. `Price` is public, so its derives are left alone even though the
//! workspace does not use all of them.
#![allow(dead_code)]

#[derive(Debug, Clone, PartialEq)]
pub struct Price(pub u32);

#[derive(Debug, Clone)]
struct Cache {
    last: Price,
}

pub fn describe(price: &Price) -> String {
    let cache = Cache { last: Price(price.0) };
    format!("{cache:?}")
}
