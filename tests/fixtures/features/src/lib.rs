//! Uses and types behind a feature that is off by default. The answer depends on compiling
//! with the feature on as well.
#![allow(dead_code)]

#[cfg(feature = "extra")]
mod gated;

/// `Clone` is used only by code under the feature, so it is used.
#[derive(Debug, Clone, PartialEq)]
pub struct Plain(u8);

#[cfg(feature = "extra")]
pub fn copy(plain: &Plain) -> Plain {
    plain.clone()
}

/// A type that only exists with the feature. The compile with all features sees it.
#[cfg(feature = "extra")]
#[derive(Debug, Clone)]
pub struct Extra(u8);

#[cfg(feature = "extra")]
pub fn show(extra: &Extra) -> String {
    format!("{extra:?}")
}

/// A type that only exists without the feature. No rule says which compile sees it, so it
/// is not a candidate, although the default compile does see it.
#[cfg(not(feature = "extra"))]
#[derive(Debug, Clone)]
pub struct Fallback(u8);

#[cfg(not(feature = "extra"))]
pub fn fallback() -> String {
    let fallback = Fallback(1);
    format!("{:?}", fallback.clone())
}

pub fn uses() -> bool {
    Plain(1) == Plain(2)
}
