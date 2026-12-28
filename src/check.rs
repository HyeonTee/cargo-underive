//! Compiles the workspace with `cargo check` and collects the compiler's errors.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

/// One message of the compiler, as `--message-format=json` gives it. Only the fields that
/// attribution reads are kept.
#[derive(Debug, Clone, Deserialize)]
pub struct Diagnostic {
    pub message: String,
    pub code: Option<Code>,
    pub level: String,
    #[serde(default)]
    pub spans: Vec<Span>,
    #[serde(default)]
    pub children: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Code {
    pub code: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Span {
    /// Absolute once [`Check::run`] returns it.
    pub file_name: PathBuf,
    pub line_start: usize,
    pub is_primary: bool,
    pub label: Option<String>,
    pub suggested_replacement: Option<String>,
    #[serde(default)]
    pub text: Vec<SpanText>,
}

/// One source line that a span touches.
#[derive(Debug, Clone, Deserialize)]
pub struct SpanText {
    pub text: String,
    /// The column where the span starts on this line, counted in characters from 1.
    pub highlight_start: usize,
    pub highlight_end: usize,
}

impl Diagnostic {
    /// The error code, such as `E0277`.
    pub fn code(&self) -> Option<&str> {
        self.code.as_ref().map(|c| c.code.as_str())
    }

    /// This diagnostic and everything below it, parents first.
    pub fn with_children(&self) -> Vec<&Diagnostic> {
        let mut all = vec![self];
        let mut at = 0;
        while at < all.len() {
            all.extend(all[at].children.iter());
            at += 1;
        }
        all
    }
}

impl SpanText {
    /// The part of the line that the span covers.
    pub fn highlighted(&self) -> &str {
        let offset = |column: usize| {
            self.text
                .char_indices()
                .nth(column.saturating_sub(1))
                .map_or(self.text.len(), |(i, _)| i)
        };
        let (start, end) = (offset(self.highlight_start), offset(self.highlight_end));
        self.text.get(start..end).unwrap_or("")
    }
}

/// What one compile gave.
#[derive(Debug)]
pub struct Outcome {
    /// Every target compiled.
    pub success: bool,
    /// The compiler's errors, in the order cargo printed them.
    pub errors: Vec<Diagnostic>,
}

#[derive(Debug)]
pub enum CheckError {
    /// cargo could not be started.
    Spawn(std::io::Error),
    /// cargo failed without a compiler error, for example on a broken manifest.
    Cargo(String),
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckError::Spawn(e) => write!(f, "could not run cargo: {e}"),
            CheckError::Cargo(stderr) => write!(f, "cargo check failed:\n{stderr}"),
        }
    }
}

impl std::error::Error for CheckError {}

/// How to compile a workspace.
#[derive(Debug, Clone)]
pub struct Check {
    /// The directory of the workspace's `Cargo.toml`.
    pub root: PathBuf,
    /// Where cargo puts its output. `None` is the workspace's own target directory.
    pub target_dir: Option<PathBuf>,
}

impl Check {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Check {
            root: root.into(),
            target_dir: None,
        }
    }

    /// Compiles every target of every member once.
    pub fn run(&self) -> Result<Outcome, CheckError> {
        // cargo sets `CARGO` for a subcommand, which keeps the toolchain the user picked.
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
        let mut command = Command::new(cargo);
        command
            .current_dir(&self.root)
            .args(["check", "--workspace", "--all-targets", "--keep-going"])
            .arg("--message-format=json")
            .stdin(Stdio::null());
        if let Some(dir) = &self.target_dir {
            command.arg("--target-dir").arg(dir);
        }
        let output = command.output().map_err(CheckError::Spawn)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut errors = parse_errors(&stdout);
        for error in &mut errors {
            make_absolute(error, &self.root);
        }
        let success = output.status.success();
        if !success && errors.is_empty() {
            return Err(CheckError::Cargo(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
        Ok(Outcome { success, errors })
    }
}

/// Reads the error diagnostics out of cargo's JSON output. Lines that are not a compiler
/// message are skipped, and so is a diagnostic cargo repeats for a second target.
fn parse_errors(stdout: &str) -> Vec<Diagnostic> {
    #[derive(Deserialize)]
    struct Line {
        reason: String,
        message: Option<serde_json::Value>,
    }
    let mut errors = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in stdout.lines() {
        let Ok(parsed) = serde_json::from_str::<Line>(line) else {
            continue;
        };
        if parsed.reason != "compiler-message" {
            continue;
        }
        let Some(message) = parsed.message else {
            continue;
        };
        let rendered = message.to_string();
        let Ok(diagnostic) = serde_json::from_value::<Diagnostic>(message) else {
            continue;
        };
        if diagnostic.level == "error" && seen.insert(rendered) {
            errors.push(diagnostic);
        }
    }
    errors
}

/// rustc names a file of the workspace relative to the workspace root.
fn make_absolute(diagnostic: &mut Diagnostic, root: &Path) {
    for span in &mut diagnostic.spans {
        if span.file_name.is_relative() {
            span.file_name = root.join(&span.file_name);
        }
    }
    for child in &mut diagnostic.children {
        make_absolute(child, root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    #[test]
    fn errors_are_read_and_everything_else_is_skipped() {
        let stdout = concat!(
            r#"{"reason":"compiler-artifact","package_id":"p","target":{"name":"x"}}"#,
            "\n",
            r#"{"reason":"compiler-message","message":{"message":"unused variable","code":null,"level":"warning","spans":[],"children":[]}}"#,
            "\n",
            r#"{"reason":"compiler-message","message":{"message":"the trait bound `A: Clone` is not satisfied","code":{"code":"E0277","explanation":null},"level":"error","spans":[{"file_name":"src/lib.rs","byte_start":1,"byte_end":2,"line_start":3,"line_end":3,"column_start":5,"column_end":6,"is_primary":true,"text":[{"text":"    a.clone()","highlight_start":5,"highlight_end":6}],"label":"here","suggested_replacement":null,"expansion":null}],"children":[{"message":"consider this","code":null,"level":"help","spans":[],"children":[],"rendered":null}],"rendered":"error..."}}"#,
            "\n",
            "not json\n",
            r#"{"reason":"build-finished","success":false}"#,
            "\n",
        );
        let errors = parse_errors(stdout);
        assert_eq!(errors.len(), 1);
        let error = &errors[0];
        assert_eq!(error.code(), Some("E0277"));
        assert_eq!(error.spans[0].line_start, 3);
        assert_eq!(error.spans[0].label.as_deref(), Some("here"));
        assert_eq!(error.spans[0].text[0].highlighted(), "a");
        assert_eq!(error.with_children().len(), 2);
    }

    #[test]
    fn a_repeated_error_is_kept_once() {
        let line = r#"{"reason":"compiler-message","message":{"message":"m","code":null,"level":"error","spans":[],"children":[]}}"#;
        assert_eq!(parse_errors(&format!("{line}\n{line}\n")).len(), 1);
    }

    #[test]
    fn the_highlight_is_counted_in_characters() {
        let text = SpanText {
            text: "주문: Leaf,".into(),
            highlight_start: 5,
            highlight_end: 9,
        };
        assert_eq!(text.highlighted(), "Leaf");
    }

    #[test]
    fn a_fixture_that_compiles_is_a_success() {
        let outcome = testutil::check("basic").run().unwrap();
        assert!(outcome.success);
        assert!(outcome.errors.is_empty());
    }

    #[test]
    fn a_broken_workspace_gives_errors_with_absolute_paths() {
        let copy = testutil::copy_of("basic", "check-broken");
        let file = copy.join("src/lib.rs");
        let source = std::fs::read_to_string(&file).unwrap();
        let types = crate::scan::scan(&source).unwrap();
        let mut all = std::collections::BTreeSet::new();
        for (ty, decl) in types.iter().enumerate() {
            for (attr, derive_attr) in decl.derive_attrs.iter().enumerate() {
                for tr in 0..derive_attr.traits.len() {
                    all.insert(crate::edit::DeriveRef { ty, attr, tr });
                }
            }
        }
        std::fs::write(&file, crate::edit::remove(&source, &types, &all)).unwrap();
        let outcome = Check::new(&copy).run().unwrap();
        assert!(!outcome.success);
        assert!(!outcome.errors.is_empty());
        for error in &outcome.errors {
            assert_eq!(error.level, "error");
            for span in error.with_children().iter().flat_map(|d| &d.spans) {
                assert!(span.file_name.is_absolute(), "{:?}", span.file_name);
            }
        }
        assert!(
            outcome
                .errors
                .iter()
                .flat_map(|e| &e.spans)
                .any(|s| s.file_name == file),
            "an error points into the edited file"
        );
    }

    #[test]
    fn a_directory_without_a_manifest_is_a_cargo_error() {
        let empty = testutil::TempDir::new("empty");
        match Check::new(empty.path()).run() {
            Err(CheckError::Cargo(stderr)) => assert!(stderr.contains("Cargo.toml"), "{stderr}"),
            other => panic!("{other:?}"),
        }
    }
}
