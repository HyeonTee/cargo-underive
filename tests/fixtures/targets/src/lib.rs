//! Derives that only a test or an example uses are used: the search compiles every target.
#![allow(dead_code)]

#[derive(Debug, PartialEq, Clone)]
pub struct Money(pub u32);

#[derive(Debug, Clone)]
pub struct Tick(pub u8);

#[derive(Debug, Clone)]
pub struct Unit(pub u8);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_is_cloned() {
        let unit = Unit(1);
        let copy = unit.clone();
        assert!(unit.0 == copy.0);
    }
}
