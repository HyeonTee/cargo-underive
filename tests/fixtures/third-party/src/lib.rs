//! A derive from a crate the search does not handle stays, with its helper attributes,
//! and it can be what uses a standard derive.
#![allow(dead_code)]

/// `thiserror::Error` needs `Debug`. `Clone` is not used.
#[derive(Debug, Clone, thiserror::Error)]
#[error("bad input: {reason}")]
pub struct Bad {
    reason: String,
}

/// `#[from]` needs nothing from `Cause` but that it is an error.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum Failure {
    #[error("io")]
    Io,
    #[error("bad")]
    Bad,
}

pub fn uses() -> String {
    let bad = Bad { reason: "x".into() };
    format!("{bad}{}", Failure::Io)
}
