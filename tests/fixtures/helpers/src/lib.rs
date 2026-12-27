//! `#[default]` only has meaning while `Default` is derived, so it goes when the derive goes.
#![allow(dead_code)]

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Mode {
    #[default]
    Fast,
    Slow,
}

#[derive(Debug, Default)]
pub enum Level {
    /// The docs of the variant stay.
    #[default]
    Low,
    High,
}

#[derive(Default)]
pub struct Conf {
    mode: Mode,
    n: u8,
}

pub fn uses() -> (bool, Level) {
    // `Conf: Default` needs `Mode: Default`.
    let conf = Conf::default();
    (matches!(conf.mode, Mode::Fast), Level::High)
}
