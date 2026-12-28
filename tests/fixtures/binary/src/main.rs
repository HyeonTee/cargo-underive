//! The binary. `cli.rs` is only part of this target.
#![allow(dead_code)]

mod cli;
mod shared;

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub verbose: bool,
}

fn main() {
    let options = Options::default();
    let command = cli::Command::Run;
    println!("{options:?} {}", cli::name(command));
}
