//! Types with type and lifetime parameters. Errors print them with their arguments,
//! as in `Wrapper<Vec<Tag<'_>>>`, and without the ones that are the default, as in `Plan`
//! for `Plan<Step>`.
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

#[derive(Debug, Clone, PartialEq)]
pub struct Step(u8);

/// The derives ask the same trait of `S`, and `S` is `Step` where nothing else is said.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan<S = Step> {
    steps: Vec<S>,
}

/// Its derives show and compare the plan through a `Box`.
#[derive(Debug, PartialEq)]
pub struct Holder {
    plan: Box<Plan>,
}

pub fn shown(other: &Holder) -> String {
    let holder = Holder {
        plan: Box::new(Plan {
            steps: vec![Step(1)],
        }),
    };
    // `Box<Plan>` is shown and compared only if `Step` is. Without `PartialEq` on `Step`,
    // the error is that `Box<Plan>` cannot be compared, and `Step` is not named.
    format!("{holder:?} {}", holder == *other)
}
