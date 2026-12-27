//! Access to `tests/fixtures` for the unit tests.

use std::path::{Path, PathBuf};

/// The directory of one fixture.
pub fn fixture(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    assert!(dir.is_dir(), "no fixture named {name}");
    dir
}

/// Every fixture directory, sorted.
pub fn fixtures() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    assert!(!dirs.is_empty());
    dirs
}

/// The `.rs` files of a fixture, sorted. Build output and the `fixed` tree are skipped.
pub fn rust_files(fixture: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![fixture.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            if path.is_dir() {
                if !matches!(name, "target" | "fixed") {
                    pending.push(path);
                }
            } else if name.ends_with(".rs") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// The lines of the fixture's `unused.txt`: file, type and trait.
pub fn unused(fixture: &Path) -> Vec<(String, String, String)> {
    std::fs::read_to_string(fixture.join("unused.txt"))
        .unwrap()
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| {
            let mut words = line.split_whitespace().map(str::to_owned);
            let mut next = || words.next().unwrap_or_else(|| panic!("bad line: {line}"));
            (next(), next(), next())
        })
        .collect()
}
