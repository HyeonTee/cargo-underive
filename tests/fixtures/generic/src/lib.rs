//! Types with type and lifetime parameters. Errors print them with their arguments,
//! as in `Wrapper<Vec<Tag<'_>>>`.
#![allow(dead_code)]

#[derive(Debug, Clone, PartialEq)]
pub struct Wrapper<T> {
    inner: T,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Tag<'a>(&'a str);

pub fn uses() -> bool {
    let wrapper = Wrapper { inner: vec![Tag("a")] };
    // `Wrapper<Vec<Tag>>: Clone` needs `Tag: Clone`, and `==` needs `Tag: PartialEq`.
    let copy = wrapper.clone();
    wrapper == copy
}
