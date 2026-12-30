//! Types with one name, inside other types. The 1.103 nightly shows `Vec<Config>` in such
//! an error and not where the `Config` it means is defined.
#![allow(dead_code)]

mod first;
mod second;

pub fn uses() -> usize {
    first::shown().len() + second::shown()
}
