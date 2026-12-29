//! `Copy` is the hard one: when it is missing the compiler reports a moved or borrowed value,
//! and some of those errors do not name the type. A missing `Clone` can be as quiet: a
//! clone of a reference takes its place, and the error is about the reference.
#![allow(dead_code)]

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level(u32);

#[derive(Debug, Clone, Copy)]
pub struct Flag(bool);

#[derive(Clone, Copy)]
pub struct Moved(u8);

#[derive(Debug, Clone)]
pub struct Settings {
    depth: u8,
    wide: bool,
}

/// Without `Settings: Clone`, `settings.clone()` copies the reference, and the error is a
/// `&Settings` where a `Settings` belongs, without a word about `Clone`.
pub fn deeper(settings: &Settings) -> Settings {
    Settings {
        depth: settings.depth + 1,
        ..settings.clone()
    }
}

pub fn uses() -> u8 {
    // Used after a move: needs `Moved: Copy`.
    let a = Moved(1);
    let b = a;
    // Only cloned: `Flag: Copy` is not needed.
    let f = Flag(true);
    let g = f.clone();
    a.0 + b.0 + u8::from(f.0) + u8::from(g.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_is_copy() {
        // Without `Level: Copy` this is "cannot move out of `level` because it is borrowed",
        // an error that names the variable and not the type.
        let level = Level(1);
        assert_eq!(level, { level });
    }
}
