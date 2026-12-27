//! Derives the search must leave alone, and text that only looks like a derive.
#![allow(dead_code)]

/// A derive written inside a macro definition is not a candidate: the macro's text is not
/// the type's source.
macro_rules! make {
    ($name:ident) => {
        #[derive(Debug, Clone)]
        pub struct $name(pub u8);
    };
}
make!(Made);

/// A derive behind `cfg_attr` is not a candidate. The plain one next to it is.
#[cfg_attr(test, derive(Debug))]
#[derive(Clone)]
pub struct Conditional(pub u8);

/// In a doc comment:
///
/// ```text
/// #[derive(Debug, Clone)]
/// struct InDocs;
/// ```
pub const IN_A_STRING: &str = "
#[derive(Debug, Clone)]
struct InAString;
";

// #[derive(Debug, Clone)]
// struct InAComment;

pub fn uses() -> u8 {
    Made(1).0 + Conditional(1).0 + IN_A_STRING.len() as u8
}
