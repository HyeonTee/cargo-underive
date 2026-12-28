//! Imports that are only there for a derive, in a crate where warnings are errors.
//! `fixed/src/lib.rs` is this file after `--fix`.
//!
//! As it is, the crate only compiles with the lints capped (ADR-0005): `BTreeMap` is
//! imported and never used.
#![deny(warnings)]
#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Debug;

/// Serialized and never deserialized: one name leaves the serde import.
#[derive(Serialize, Deserialize)]
pub struct Wire {
    #[serde(rename = "n")]
    name: String,
}

pub mod keys {
    use std::hash::Hash;

    /// Compared and never hashed: the import in this module goes whole.
    #[derive(PartialEq, Eq, Hash)]
    pub struct Key(pub u8);
}

/// `Debug` is derived and also named in a bound, so its import stays.
#[derive(Debug)]
pub struct Shown(u8);

fn show(value: &impl Debug) -> usize {
    format!("{value:?}").len()
}

pub fn uses() -> usize {
    let wire = Wire { name: "a".into() };
    let sent = serde_json::to_string(&wire).unwrap_or_default();
    sent.len() + show(&Shown(1)) + usize::from(keys::Key(1) == keys::Key(2))
}
