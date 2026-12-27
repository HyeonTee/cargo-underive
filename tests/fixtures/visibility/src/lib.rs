//! A crate that can be published (no `publish = false`): derives on `pub` types are not
//! candidates, because code outside the workspace may use them (ADR-0003).
#![allow(dead_code)]

#[derive(Debug, Clone)]
pub struct Public {
    pub a: u8,
}

#[derive(Debug, Clone)]
pub(crate) struct Scoped {
    a: u8,
}

#[derive(Debug, Clone)]
struct Private {
    a: u8,
}

mod inner {
    /// `pub` in a private module: not reachable from outside, but treated as public.
    #[derive(Debug, Clone)]
    pub struct Hidden {
        pub a: u8,
    }
}

pub fn uses() -> u8 {
    let scoped = Scoped { a: 1 };
    let copy = scoped.clone();
    let private = Private { a: 2 };
    let hidden = inner::Hidden { a: 3 };
    scoped.a + copy.a + private.a + hidden.a
}
