//! The plain cases: a derive is used by a method call, a bound, a formatting string or a
//! collection, or by nothing.
#![allow(dead_code)]

use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(u32);

#[derive(Debug, Clone, Default)]
pub struct Inner {
    v: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Outer {
    inner: Inner,
    id: Id,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pt {
    x: i32,
    y: i32,
}

#[derive(Debug, Clone)]
pub struct Unused {
    a: i32,
}

fn takes_clone<T: Clone>(t: &T) -> T {
    t.clone()
}

pub fn uses() -> String {
    let mut map = HashMap::new();
    map.insert(Id(2), 1);
    let mut set = BTreeSet::new();
    set.insert(Id(3));
    let outer = Outer { inner: Inner { v: vec![] }, id: Id(1) };
    let copy = takes_clone(&outer);
    let debug = format!("{:?}", copy.inner);
    let p = Pt { x: 1, y: 2 };
    let q = p;
    let equal = p == q;
    format!("{debug}{equal}{}", map.len() + set.len())
}
