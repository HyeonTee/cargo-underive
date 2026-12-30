//! Derives whose removal compiles and means something else (ADR-0014). They are not
//! candidates; the ones next to them are.
#![allow(dead_code)]

use std::ops::Deref;

/// Without `Ord`, `a.cmp(b)` compares the names alone. `Copy`, `Eq`, `Default` and
/// `Deserialize` have no method that a `String` could answer.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Item {
    name: String,
    rank: u32,
}

impl Deref for Item {
    type Target = String;

    fn deref(&self) -> &String {
        &self.name
    }
}

/// Another derive may read `rename_all`, as `ts-rs` and `schemars` do.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{user_name}")]
pub struct Shared {
    user_name: String,
}

/// Nothing else on this type can read the attribute.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[must_use]
pub struct Alone {
    user_name: String,
}

/// There is no `#[serde(...)]` here that could be lost.
#[derive(Debug, serde::Serialize, thiserror::Error)]
#[error("plain")]
pub struct Plain;

pub fn sort(items: &mut [Item]) {
    items.sort_by(|a, b| a.cmp(b));
}
