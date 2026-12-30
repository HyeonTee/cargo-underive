//! Has a `Config` too, and uses none of its derives.
mod config;

pub fn shown() -> usize {
    let all = [config::Config { y: 2 }];
    all.len()
}
