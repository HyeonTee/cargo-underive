//! Prints its `Config`. The error is in this directory, and so is the type.
mod config;

#[derive(Debug)]
struct Holder {
    all: Vec<config::Config>,
}

pub fn shown() -> String {
    let all = vec![config::Config { x: 1 }];
    format!("{:?}", Holder { all })
}
