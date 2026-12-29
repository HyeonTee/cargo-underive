//! Derives that only a doc test uses (ADR-0007). `cargo check` does not compile doc tests.
//!
//! ```
//! use fixture_doc_tests::Point;
//!
//! let a = Point { x: 1 };
//! let b = a.clone();
//! assert_eq!(a, b);
//! ```

/// The doc test of the crate uses `Clone` by a call, and `PartialEq` and `Debug` through
/// `assert_eq!`. `Eq` and `Hash` are used by nothing.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Point {
    pub x: i32,
}

/// A doc test that is compiled and not run uses `Default`:
///
/// ```no_run
/// let limits = fixture_doc_tests::Limits::default();
/// assert_eq!(limits.max, 0);
/// ```
#[derive(Default, Clone)]
pub struct Limits {
    pub max: u32,
}

/// An ignored doc test is not compiled, so this does not use `Clone`:
///
/// ```ignore
/// let copy = rank.clone();
/// ```
#[derive(Clone)]
pub struct Rank(pub u8);

/// `PartialEq` is used here, in the library. `Debug` is used by nothing.
#[derive(Debug, PartialEq)]
pub enum Mode {
    Strict,
    Loose,
}

/// A doc test that fails when it is not run, and compiles:
///
/// ```should_panic
/// fixture_doc_tests::refuse(&fixture_doc_tests::Mode::Strict);
/// ```
pub fn refuse(mode: &Mode) {
    if *mode == Mode::Strict {
        panic!("strict");
    }
}
