//! Closed member. `Key` is public and a candidate; the only uses are in `app`, so they
//! show up one round after this crate compiles.
#![allow(dead_code)]

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct Key(pub u8);
