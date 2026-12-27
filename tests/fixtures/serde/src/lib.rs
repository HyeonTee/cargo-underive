//! serde's derives and their `#[serde(...)]` attributes, on types and on fields.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

/// Only serialized.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    #[serde(rename = "n")]
    name: String,
    #[serde(default)]
    level: u8,
}

/// Only deserialized.
#[derive(Debug, Serialize, Deserialize)]
pub struct Reply {
    #[serde(default)]
    ok: bool,
}

/// Neither: the `#[serde(...)]` attributes have to go with the derives.
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "kind")]
pub enum Event {
    Tick {
        #[serde(rename = "p")]
        price: u32,
    },
    Stop,
}

/// Serialized, which needs `Inner: Serialize`.
#[derive(serde::Serialize)]
pub struct Nested {
    inner: Inner,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Inner {
    #[serde(default)]
    x: u8,
}

pub fn uses() -> (String, bool, String) {
    let request = Request { name: "a".into(), level: 1 };
    let sent = serde_json::to_string(&request).unwrap_or_default();
    let reply: Reply = serde_json::from_str("{}").unwrap_or(Reply { ok: false });
    let nested = serde_json::to_string(&Nested { inner: Inner { x: 1 } }).unwrap_or_default();
    (sent, reply.ok, nested)
}
