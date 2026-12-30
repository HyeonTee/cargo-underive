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

/// A relative path as the fixture files write it, with `/` on every platform.
pub fn slashes(path: &Path) -> String {
    path.to_str().unwrap().replace('\\', "/")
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

/// A check of one fixture, as it is in the repository.
pub fn check(name: &str) -> crate::check::Check {
    crate::check::Check {
        root: fixture(name),
        features: crate::check::Features::Default,
        target: None,
        target_dir: Some(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target/fixtures")
                .join(name),
        ),
        lint_cap: None,
        clippy: false,
        sources: None,
        known_warnings: None,
    }
}

/// The files of a copy, as a run that has just started has them.
pub fn files(copy: &Path) -> crate::files::Files {
    let dir = crate::files::journal_dir(&copy.join("target"), copy);
    crate::files::Files::open(&dir).unwrap().0
}

/// A copy of one fixture that a test may edit, at `target/work/<label>`.
///
/// Each test passes its own label. cargo gives a workspace the same build files wherever
/// it is, so two copies must not share a target directory. The copy keeps its own between
/// runs, which saves building the fixture's dependencies again.
pub fn copy_of(name: &str, label: &str) -> PathBuf {
    let copy = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/work")
        .join(label);
    if copy.exists() {
        for entry in std::fs::read_dir(&copy).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().unwrap() != "target" {
                    std::fs::remove_dir_all(&path).unwrap();
                }
            } else {
                std::fs::remove_file(&path).unwrap();
            }
        }
    }
    copy_dir(&fixture(name), &copy);
    copy
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            if path.file_name().unwrap() != "target" {
                copy_dir(&path, &target);
            }
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

/// A directory outside the repository that is deleted when the value is dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let unique = format!(
            "cargo-underive-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        // The same path the compiler reports, also where the temporary directory is a link.
        TempDir(crate::workspace::resolved(&dir).unwrap())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
