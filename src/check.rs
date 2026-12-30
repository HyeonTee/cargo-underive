//! Compiles the workspace with `cargo check` and collects what the compiler says.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;

/// One message of the compiler, as `--message-format=json` gives it. Only the fields that
/// are read somewhere are kept.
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
    /// An error number such as `E0277`, or the name of a lint such as `unused_imports`.
    pub code: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Span {
    /// Absolute once [`Check::run`] returns it.
    pub file_name: PathBuf,
    /// The bytes of the file that the span covers.
    #[serde(default)]
    pub byte_start: usize,
    #[serde(default)]
    pub byte_end: usize,
    /// Counted from 1.
    #[serde(default)]
    pub line_start: usize,
    pub is_primary: bool,
    pub label: Option<String>,
    /// The text the compiler proposes to put in place of the span.
    pub suggested_replacement: Option<String>,
    /// `MachineApplicable` when the proposal can be applied without a person looking at it.
    pub suggestion_applicability: Option<String>,
    #[serde(default)]
    pub text: Vec<SpanText>,
    /// For a span in the code that a macro wrote, where the macro is called.
    #[serde(default)]
    pub expansion: Option<Box<Expansion>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Expansion {
    pub span: Span,
}

impl Span {
    /// The place in the source that this span comes from: itself, or the call of the
    /// outermost macro it was written by.
    pub fn call_site(&self) -> &Span {
        let mut span = self;
        while let Some(expansion) = &span.expansion {
            span = &expansion.span;
        }
        span
    }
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
    /// The error number or the lint name.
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
    /// The compiler's warnings about imports that nothing uses.
    pub unused_imports: Vec<Diagnostic>,
    /// Every other warning of a lint.
    pub warnings: Vec<Diagnostic>,
    /// The source files that went into the targets that compiled, as the compiler's
    /// dependency files list them. A file of the workspace that is missing here was not
    /// part of any target, or sits behind a `#[cfg]` that was off.
    pub compiled: BTreeSet<PathBuf>,
    /// The part of `compiled` that went into a target other crates can depend on: a
    /// library or a procedural macro, and not a binary, test, example or benchmark.
    pub in_libraries: BTreeSet<PathBuf>,
    /// The manifests of the packages of which cargo compiled a target in this run, and did
    /// not take it from its cache.
    pub rebuilt: BTreeSet<PathBuf>,
    /// Where the errors are from, when it did not succeed.
    pub errors_from: Source,
}

/// What a compile that did not succeed has as its errors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    /// The compiler's errors.
    Compiler,
    /// It compiled, with warnings that the unchanged workspace does not have (ADR-0008).
    NewWarnings,
    /// The errors of the doc tests, which were compiled because everything else compiled
    /// (ADR-0007).
    DocTests,
}

/// What tells one warning from another across edits: the file, the lint and the message.
/// Line numbers move when derives are removed.
pub type WarningKey = (PathBuf, String, String);

/// How many warnings there are of each kind.
pub fn count_warnings(warnings: &[Diagnostic]) -> BTreeMap<WarningKey, usize> {
    let mut counts = BTreeMap::new();
    for warning in warnings {
        *counts.entry(warning_key(warning)).or_default() += 1;
    }
    counts
}

fn warning_key(warning: &Diagnostic) -> WarningKey {
    let file = warning
        .spans
        .iter()
        .find(|span| span.is_primary)
        .map(|span| span.file_name.clone())
        .unwrap_or_default();
    let lint = warning.code().unwrap_or("").to_owned();
    (file, lint, warning.message.clone())
}

/// What compiling the doc tests of the workspace gave ([`Check::doc_tests`]).
pub struct DocTests {
    /// The compile errors, of the doc tests and of the libraries they are linked with.
    /// Empty when everything compiled.
    pub errors: Vec<Diagnostic>,
    /// The summary line of each test harness, without the time it took: how many doc tests
    /// passed and failed. A doc test that compiles can still fail, which says nothing about
    /// a derive; but with the same doc tests the same ones fail.
    pub results: Vec<String>,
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

/// The features a compile turns on.
#[derive(Debug, Clone, PartialEq)]
pub enum Features {
    /// The default features of each crate.
    Default,
    /// `--all-features`.
    All,
    /// `--no-default-features`.
    NoDefault,
    /// `--features` with this list, on top of the default features.
    List(String),
}

impl Features {
    fn args(&self) -> Vec<&str> {
        match self {
            Features::Default => vec![],
            Features::All => vec!["--all-features"],
            Features::NoDefault => vec!["--no-default-features"],
            Features::List(list) => vec!["--features", list],
        }
    }

    /// For messages: `default features`, `all features`, `no default features` or
    /// `features a,b`.
    pub fn name(&self) -> String {
        match self {
            Features::Default => "default features".to_owned(),
            Features::All => "all features".to_owned(),
            Features::NoDefault => "no default features".to_owned(),
            Features::List(list) => format!("features {list}"),
        }
    }
}

/// How to compile a workspace: one check configuration.
#[derive(Debug, Clone)]
pub struct Check {
    /// The directory of the workspace's `Cargo.toml`.
    pub root: PathBuf,
    pub features: Features,
    /// The platform to compile for, as a target triple. `None` is the one cargo runs on.
    pub target: Option<String>,
    /// Where cargo puts its output. `None` is the workspace's own target directory.
    pub target_dir: Option<PathBuf>,
    /// The cargo-underive binary, to run as the compiler wrapper of the workspace's crates
    /// so that a denied lint stays a warning (ADR-0005), and in place of each doc test so
    /// that none is run (ADR-0007). `None` compiles as cargo would, and runs the doc tests.
    pub lint_cap: Option<PathBuf>,
    /// Compile with `cargo clippy` in place of `cargo check`, so that the warnings are
    /// clippy's as well as the compiler's (ADR-0010).
    pub clippy: bool,
    /// The files this configuration compiles, once a compile has told. A file that is only
    /// part of the crate with a feature on is not in the set of a compile without it.
    pub sources: Option<BTreeSet<PathBuf>>,
    /// The warnings of the unchanged workspace in this configuration, once a compile has
    /// told ([`count_warnings`]).
    pub known_warnings: Option<BTreeMap<WarningKey, usize>>,
}

/// Set once the process was asked to stop.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// The cargo processes that are running now, by process id, so that [`interrupt`] can
/// stop them.
static RUNNING: Mutex<BTreeMap<u32, Child>> = Mutex::new(BTreeMap::new());

fn running() -> MutexGuard<'static, BTreeMap<u32, Child>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Asks the search to stop: for Ctrl-C and for the signals that end a process (SIGTERM,
/// SIGHUP).
///
/// The cargo that is running is stopped as well. Ctrl-C in a terminal reaches cargo on its
/// own, but a signal sent to this process alone does not, and whoever sent it may not wait
/// for a compile to finish before it kills the process for good.
pub fn interrupt() {
    INTERRUPTED.store(true, Ordering::SeqCst);
    for child in running().values_mut() {
        let _ = child.kill();
    }
}

/// Whether [`interrupt`] was called.
pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

/// Set while a compile that takes long should say that it is still going.
static PROGRESS: AtomicBool = AtomicBool::new(false);

/// How long a compile is quiet before it says how far it is, and between two such lines.
const PROGRESS_EVERY: Duration = Duration::from_secs(10);

/// Turns the progress lines on or off. They are for the compiles of the unchanged
/// workspace: the first one of a workspace builds every dependency, and nothing else is
/// printed while it does.
pub fn show_progress(on: bool) {
    PROGRESS.store(on, Ordering::SeqCst);
}

/// The crate that a status line of cargo is about: `serde v1.0.230` for
/// `   Compiling serde v1.0.230` and for `    Checking app v0.1.0 (/path/to/app)`. The line
/// can come with colours.
fn crate_in_status(line: &str) -> Option<String> {
    // A colour is an escape character and what follows it up to a letter.
    let mut plain = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            chars.by_ref().find(char::is_ascii_alphabetic);
        } else {
            plain.push(c);
        }
    }
    let plain = plain.trim();
    let name = plain
        .strip_prefix("Compiling ")
        .or_else(|| plain.strip_prefix("Checking "))?;
    Some(name.split(" (").next().unwrap_or(name).to_owned())
}

/// What is said while a compile goes on.
fn progress_line(elapsed: Duration, crates: usize, last: &str) -> String {
    let seconds = elapsed.as_secs();
    if crates == 0 {
        return format!("  still compiling after {seconds} seconds");
    }
    let plural = if crates == 1 { "crate" } else { "crates" };
    format!("  still compiling after {seconds} seconds: {crates} {plural} so far, now {last}")
}

/// Runs the command to its end and returns what it printed, as `Command::output` does,
/// but keeps the child where [`interrupt`] finds it, and says how far it is when it takes
/// long ([`show_progress`]).
fn output_of(command: &mut Command) -> std::io::Result<Output> {
    fn read_all(pipe: Option<impl Read>) -> Vec<u8> {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    }
    // As `read_all`, and counts the crates cargo says it compiles.
    fn read_status(pipe: Option<impl Read>, seen: &Mutex<(usize, String)>) -> Vec<u8> {
        let mut bytes = Vec::new();
        let Some(pipe) = pipe else {
            return bytes;
        };
        let mut pipe = BufReader::new(pipe);
        loop {
            let from = bytes.len();
            match pipe.read_until(b'\n', &mut bytes) {
                Ok(0) | Err(_) => return bytes,
                Ok(_) => {}
            }
            let line = String::from_utf8_lossy(&bytes[from..]);
            if let Some(name) = crate_in_status(&line) {
                let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
                seen.0 += 1;
                seen.1 = name;
            }
        }
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let id = child.id();
    running().insert(id, child);
    // A request to stop that came before the child was stored did not reach it.
    if interrupted() {
        interrupt();
    }
    // Both pipes are read at once: a child that fills one while the other is being read
    // would wait forever.
    let started = Instant::now();
    let seen = Mutex::new((0, String::new()));
    let ended = AtomicBool::new(false);
    let (stdout, stderr) = std::thread::scope(|scope| {
        let stderr = scope.spawn(|| read_status(stderr, &seen));
        scope.spawn(|| {
            let mut next = PROGRESS_EVERY;
            while !ended.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
                if started.elapsed() >= next {
                    next += PROGRESS_EVERY;
                    if PROGRESS.load(Ordering::SeqCst) {
                        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
                        eprintln!("{}", progress_line(started.elapsed(), seen.0, &seen.1));
                    }
                }
            }
        });
        let read = (read_all(stdout), stderr.join().unwrap_or_default());
        ended.store(true, Ordering::SeqCst);
        read
    });
    let child = running().remove(&id);
    let status = child.expect("the child was stored above").wait()?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Tells the cargo-underive binary that it was started as the compiler wrapper.
pub const WRAPPER_ENV: &str = "CARGO_UNDERIVE_RUSTC_WRAPPER";

/// The first argument of the cargo-underive binary when it was started in place of a doc
/// test (ADR-0007). The doc test's executable and its arguments follow.
pub const RUNNER_ARG: &str = "--stand-in-for-a-doc-test";

/// Whether `cargo clippy` can be run with the toolchain that is in use.
pub fn clippy_is_installed() -> bool {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    Command::new(cargo)
        .args(["clippy", "--version"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The platform cargo compiles for when no target is named, as `cargo -vV` prints it.
pub fn host() -> Option<String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let output = Command::new(cargo)
        .arg("-vV")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(|host| host.trim().to_owned())
}

impl Check {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Check {
            root: root.into(),
            features: Features::Default,
            target: None,
            target_dir: None,
            lint_cap: None,
            clippy: false,
            sources: None,
            known_warnings: None,
        }
    }

    /// The warnings of a compile that the unchanged workspace does not have (ADR-0008).
    /// Nothing is new while the warnings of the unchanged workspace are not known.
    pub fn new_warnings(&self, outcome: &Outcome) -> Vec<Diagnostic> {
        let Some(known) = &self.known_warnings else {
            return Vec::new();
        };
        let mut left = known.clone();
        let mut new = Vec::new();
        for warning in &outcome.warnings {
            match left.get_mut(&warning_key(warning)) {
                Some(count) if *count > 0 => *count -= 1,
                _ => new.push(warning.clone()),
            }
        }
        new
    }

    /// Compiles every target of every member once.
    /// For messages: the features, and the target when it is not the one cargo runs on.
    pub fn name(&self) -> String {
        match &self.target {
            Some(target) => format!("{} for {target}", self.features.name()),
            None => self.features.name(),
        }
    }

    /// `cargo` with one of its commands, and what every compile of this configuration
    /// shares: the features, the target directory and the capped lints.
    fn cargo(&self, command: &[&str]) -> Command {
        // cargo sets `CARGO` for a subcommand, which keeps the toolchain the user picked.
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
        let mut cargo = Command::new(cargo);
        cargo
            .current_dir(&self.root)
            .args(command)
            .arg("--message-format=json")
            .args(self.features.args())
            .stdin(Stdio::null());
        if let Some(dir) = &self.target_dir {
            cargo.arg("--target-dir").arg(dir);
        }
        // A wrapper the user has set stays in charge: two cannot be chained. `cargo clippy`
        // is one itself, and takes the cap as an argument of its own.
        if let Some(wrapper) = &self.lint_cap
            && command.first() != Some(&"clippy")
            && std::env::var_os("RUSTC_WORKSPACE_WRAPPER").is_none()
        {
            cargo
                .env("RUSTC_WORKSPACE_WRAPPER", wrapper)
                .env(WRAPPER_ENV, "1");
        }
        cargo
    }

    /// Compiles the doc tests of every member, without running them (ADR-0007).
    ///
    /// `cargo check` does not compile doc tests, and cargo has no command that compiles
    /// them and stops there. So this is `cargo test --doc`, with the cargo-underive binary
    /// set as the program that runs a test executable: it gets the executable and does
    /// nothing with it. A cargo that does not hand doc tests to that program runs them.
    ///
    /// `host` is the platform the doc tests are compiled for ([`host`]). Without it, or
    /// without the binary, the doc tests are run.
    pub fn doc_tests(&self, host: Option<&str>) -> Result<DocTests, CheckError> {
        // Every member's doc tests are compiled, also after those of another one failed.
        let mut command = self.cargo(&["test", "--doc", "--workspace", "--no-fail-fast"]);
        // The compiler's errors are read as text, so they must come without colours.
        command.args(["--color", "never"]);
        if let (Some(stand_in), Some(host)) = (&self.lint_cap, host) {
            let quoted =
                |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
            command.arg("--config").arg(format!(
                "target.{}.runner=[{}, {}]",
                quoted(host),
                quoted(&stand_in.to_string_lossy()),
                quoted(RUNNER_ARG)
            ));
        }
        let output = output_of(&mut command).map_err(CheckError::Spawn)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let failure = || CheckError::Cargo(String::from_utf8_lossy(&output.stderr).into_owned());
        // The libraries are built first, and cargo says how that went.
        let built = stdout.lines().find_map(|line| {
            let line: serde_json::Value = serde_json::from_str(line).ok()?;
            (line["reason"] == "build-finished").then(|| line["success"] == true)
        });
        let mut errors = match built {
            Some(true) => Vec::new(),
            Some(false) => {
                let mut errors = parse(&stdout).errors;
                if errors.is_empty() {
                    return Err(failure());
                }
                for diagnostic in &mut errors {
                    make_absolute(diagnostic, &self.root);
                }
                errors
            }
            None => return Err(failure()),
        };
        let (in_doc_tests, results) = parse_doc_tests(&stdout);
        errors.extend(in_doc_tests);
        Ok(DocTests { errors, results })
    }

    pub fn run(&self) -> Result<Outcome, CheckError> {
        let check = if self.clippy { "clippy" } else { "check" };
        let mut command = self.cargo(&[check, "--workspace", "--all-targets", "--keep-going"]);
        if let Some(target) = &self.target {
            command.arg("--target").arg(target);
        }
        // What follows `--` goes to the compiler for the workspace's crates, as the
        // wrapper's cap does without clippy (ADR-0005).
        if self.clippy && self.lint_cap.is_some() {
            command.args(["--", "--cap-lints", "warn"]);
        }
        let output = output_of(&mut command).map_err(CheckError::Spawn)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let Parsed {
            mut errors,
            mut unused_imports,
            mut warnings,
            artifacts,
            rebuilt,
        } = parse(&stdout);
        for diagnostic in errors
            .iter_mut()
            .chain(&mut unused_imports)
            .chain(&mut warnings)
        {
            make_absolute(diagnostic, &self.root);
        }
        let mut compiled = BTreeSet::new();
        let mut in_libraries = BTreeSet::new();
        for (artifact, library) in &artifacts {
            if let Some(text) = dep_info_of(artifact).and_then(|p| std::fs::read_to_string(p).ok())
            {
                for source in sources_in_dep_info(&text) {
                    let path = self.root.join(source);
                    let path = crate::workspace::resolved(&path).unwrap_or(path);
                    if *library {
                        in_libraries.insert(path.clone());
                    }
                    compiled.insert(path);
                }
            }
        }
        let success = output.status.success();
        if !success && errors.is_empty() {
            return Err(CheckError::Cargo(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
        Ok(Outcome {
            success,
            errors,
            unused_imports,
            warnings,
            compiled,
            in_libraries,
            rebuilt,
            errors_from: Source::Compiler,
        })
    }
}

/// Reads what the doc tests printed: the compile errors, and the summary lines.
///
/// A doc test that does not compile is listed as failed, with the compiler's errors as
/// text and then the line `Couldn't compile the test.`. Each error becomes a diagnostic
/// with the first line as its message and the rest as a note, which is what
/// [`crate::attribute`] reads. A doc test that failed in another way is not an error here.
fn parse_doc_tests(stdout: &str) -> (Vec<Diagnostic>, Vec<String>) {
    let plain = |message: &str, level: &str| Diagnostic {
        message: message.to_owned(),
        code: None,
        level: level.to_owned(),
        spans: Vec::new(),
        children: Vec::new(),
    };
    let mut errors = Vec::new();
    let mut results = Vec::new();
    // The output of the failed doc test that is being read: `---- name stdout ----` and
    // the lines after it.
    let mut section: Option<Vec<&str>> = None;
    for line in stdout.lines().chain(["failures:"]) {
        if let Some(result) = line.strip_prefix("test result: ") {
            let counts = result.split("; finished in").next().unwrap_or(result);
            results.push(counts.to_owned());
        }
        let starts = line.starts_with("---- ") && line.ends_with(" ----");
        if !(starts || line == "failures:") {
            if let Some(lines) = &mut section {
                lines.push(line);
            }
            continue;
        }
        let ended = section.replace(Vec::new()).unwrap_or_default();
        if !starts {
            section = None;
        }
        if !ended.contains(&"Couldn't compile the test.") {
            continue;
        }
        let before = errors.len();
        let mut lines = ended.iter().peekable();
        while let Some(line) = lines.next() {
            let Some(rest) = line.strip_prefix("error") else {
                continue;
            };
            let (code, message) = match rest.strip_prefix('[').and_then(|r| r.split_once("]: ")) {
                Some((code, message)) => (Some(code), message),
                None => match rest.strip_prefix(": ") {
                    Some(message) => (None, message),
                    None => continue,
                },
            };
            let mut below = Vec::new();
            while let Some(next) = lines.next_if(|next| !next.starts_with("error")) {
                below.push(*next);
            }
            if message.starts_with("aborting due to") {
                continue;
            }
            let mut error = plain(message, "error");
            error.code = code.map(|code| Code {
                code: code.to_owned(),
            });
            if !below.is_empty() {
                error.children.push(plain(&below.join("\n"), "note"));
            }
            errors.push(error);
        }
        // Not a line of it was read as an error, but it did not compile.
        if errors.len() == before {
            errors.push(plain("a doc test does not compile", "error"));
        }
    }
    (errors, results)
}

/// Reads cargo's JSON output: the error diagnostics, and the files of the artifacts.
/// Lines that are neither are skipped, and so is a diagnostic cargo repeats for a second
/// target.
fn parse(stdout: &str) -> Parsed {
    #[derive(Deserialize)]
    struct Line {
        reason: String,
        message: Option<serde_json::Value>,
        #[serde(default)]
        filenames: Vec<PathBuf>,
        target: Option<Target>,
        manifest_path: Option<PathBuf>,
        fresh: Option<bool>,
    }
    #[derive(Deserialize)]
    struct Target {
        #[serde(default)]
        kind: Vec<String>,
    }
    let mut errors = Vec::new();
    let mut unused_imports = Vec::new();
    let mut warnings = Vec::new();
    let mut artifacts = Vec::new();
    let mut rebuilt = BTreeSet::new();
    let mut seen = std::collections::HashSet::new();
    for line in stdout.lines() {
        let Ok(parsed) = serde_json::from_str::<Line>(line) else {
            continue;
        };
        if parsed.reason == "compiler-artifact" {
            // Without a kind, assume the kind that asks for more care.
            let library = parsed
                .target
                .is_none_or(|t| t.kind.is_empty() || t.kind.iter().any(|k| is_library_kind(k)));
            artifacts.extend(parsed.filenames.into_iter().map(|file| (file, library)));
            if let (Some(manifest), Some(false)) = (parsed.manifest_path, parsed.fresh) {
                rebuilt.insert(crate::workspace::resolved(&manifest).unwrap_or(manifest));
            }
        }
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
        if !seen.insert(rendered) {
            continue;
        }
        if diagnostic.level == "error" {
            errors.push(diagnostic);
        } else if diagnostic.level == "warning" && diagnostic.code() == Some("unused_imports") {
            unused_imports.push(diagnostic);
        } else if diagnostic.level == "warning" && diagnostic.code().is_some() {
            // Without the name of a lint it is the count of the warnings, and the like.
            warnings.push(diagnostic);
        }
    }
    Parsed {
        errors,
        unused_imports,
        warnings,
        artifacts,
        rebuilt,
    }
}

struct Parsed {
    errors: Vec<Diagnostic>,
    unused_imports: Vec<Diagnostic>,
    warnings: Vec<Diagnostic>,
    /// The files of every artifact, fresh or not, each with whether its target is one that
    /// other crates can depend on.
    artifacts: Vec<(PathBuf, bool)>,
    rebuilt: BTreeSet<PathBuf>,
}

/// Whether a target of this kind can be a dependency of another crate. `lib`, `rlib`,
/// `dylib`, `cdylib`, `staticlib` and `proc-macro` can; the kinds named here cannot.
pub fn is_library_kind(kind: &str) -> bool {
    !matches!(kind, "bin" | "test" | "example" | "bench" | "custom-build")
}

/// The dependency file the compiler wrote next to an artifact: `deps/libfoo-1a2b.rmeta`
/// has `deps/foo-1a2b.d`.
fn dep_info_of(artifact: &Path) -> Option<PathBuf> {
    let stem = artifact.file_stem()?.to_str()?;
    let stem = stem.strip_prefix("lib").unwrap_or(stem);
    Some(artifact.with_file_name(format!("{stem}.d")))
}

/// The source files a dependency file lists. Each has a line of its own that ends in a
/// colon, and a space in a path is written `\ `.
fn sources_in_dep_info(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| line.strip_suffix(':'))
        .filter(|path| !path.is_empty() && !path.starts_with('#'))
        .map(|path| PathBuf::from(path.replace("\\ ", " ")))
        .collect()
}

/// rustc names a file of the workspace relative to the workspace root.
fn make_absolute(diagnostic: &mut Diagnostic, root: &Path) {
    for mut span in &mut diagnostic.spans {
        loop {
            if span.file_name.is_relative() {
                span.file_name = root.join(&span.file_name);
            }
            match &mut span.expansion {
                Some(expansion) => span = &mut expansion.span,
                None => break,
            }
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
    fn a_doc_test_that_does_not_compile_gives_its_errors() {
        let stdout = "\
{\"reason\":\"build-finished\",\"success\":true}

running 3 tests
test src/lib.rs - (line 12) - compile fail ... ok
test src/lib.rs - (line 1) ... FAILED
test src/lib.rs - (line 8) ... FAILED

failures:

---- src/lib.rs - (line 1) stdout ----
error[E0599]: no method named `clone` found for struct `Point` in the current scope
 --> src/lib.rs:4:11
  |
6 | let b = a.clone();
  |           ^^^^^ method not found in `Point`

error: `Point` doesn't implement `Debug`
 --> src/lib.rs:5:1

error: aborting due to 2 previous errors

For more information about this error, try `rustc --explain E0599`.
Couldn't compile the test.
---- src/lib.rs - (line 8) stdout ----
Test executable succeeded, but it's marked `should_panic`.

failures:
    src/lib.rs - (line 1)
    src/lib.rs - (line 8)

test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s

";
        let (errors, results) = parse_doc_tests(stdout);
        let read: Vec<(Option<&str>, &str)> = errors
            .iter()
            .map(|e| (e.code(), e.message.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                (
                    Some("E0599"),
                    "no method named `clone` found for struct `Point` in the current scope"
                ),
                (None, "`Point` doesn't implement `Debug`"),
            ]
        );
        // What is below the first line is kept, for the readings that need it.
        assert!(
            errors[0].children[0]
                .message
                .contains("method not found in `Point`")
        );
        // The search reads them as it reads the compiler's own.
        let needs = crate::attribute::attribute(&errors[0]);
        assert_eq!(needs[0].type_name, "Point");
        assert_eq!(needs[0].tr, crate::scan::Trait::Clone);
        assert_eq!(
            results,
            ["FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out"]
        );
    }

    #[test]
    fn a_doc_test_that_fails_when_it_runs_is_not_an_error() {
        let stdout = "\
running 2 tests
test src/lib.rs - (line 1) ... ok
test src/lib.rs - (line 8) ... FAILED

failures:

---- src/lib.rs - (line 8) stdout ----
Test executable succeeded, but it's marked `should_panic`.

failures:
    src/lib.rs - (line 8)

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s

   Doc-tests other

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
";
        let (errors, results) = parse_doc_tests(stdout);
        assert!(errors.is_empty());
        assert_eq!(
            results,
            [
                "FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out",
                "ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
            ]
        );
    }

    #[test]
    fn a_doc_test_that_does_not_compile_is_an_error_even_when_nothing_is_read() {
        let stdout = "\
failures:

---- src/lib.rs - (line 1) stdout ----
something the compiler has never said before
Couldn't compile the test.

failures:
    src/lib.rs - (line 1)
";
        let (errors, _) = parse_doc_tests(stdout);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].message, "a doc test does not compile");
    }

    #[test]
    fn the_crate_of_a_status_line_is_read_with_and_without_colours() {
        let name = |line: &str| crate_in_status(line);
        assert_eq!(
            name("   Compiling serde v1.0.230\n").as_deref(),
            Some("serde v1.0.230")
        );
        assert_eq!(
            name("    Checking app v0.1.0 (/path/to/app)\n").as_deref(),
            Some("app v0.1.0")
        );
        assert_eq!(
            name("\u{1b}[1m\u{1b}[92m   Compiling\u{1b}[0m syn v3.0.10\r\n").as_deref(),
            Some("syn v3.0.10")
        );
        assert_eq!(
            crate_in_status("    Finished `dev` profile in 2.10s\n"),
            None
        );
        assert_eq!(crate_in_status("warning: unused variable: `x`\n"), None);
        assert_eq!(crate_in_status("\n"), None);
    }

    #[test]
    fn a_long_compile_says_how_far_it_is() {
        assert_eq!(
            progress_line(Duration::from_secs(20), 85, "regex v1.12.0"),
            "  still compiling after 20 seconds: 85 crates so far, now regex v1.12.0"
        );
        assert_eq!(
            progress_line(Duration::from_millis(10_400), 1, "app v0.1.0"),
            "  still compiling after 10 seconds: 1 crate so far, now app v0.1.0"
        );
        assert_eq!(
            progress_line(Duration::from_secs(10), 0, ""),
            "  still compiling after 10 seconds"
        );
    }

    #[test]
    fn a_warning_is_new_when_there_are_more_of_its_kind_than_before() {
        let warning = |file: &str, message: &str| Diagnostic {
            message: message.to_owned(),
            code: Some(Code {
                code: "dead_code".to_owned(),
            }),
            level: "warning".to_owned(),
            spans: vec![Span {
                file_name: file.into(),
                is_primary: true,
                ..Span::default()
            }],
            children: Vec::new(),
        };
        let outcome = |warnings: Vec<Diagnostic>| Outcome {
            success: true,
            errors: Vec::new(),
            unused_imports: Vec::new(),
            warnings,
            compiled: BTreeSet::new(),
            in_libraries: BTreeSet::new(),
            rebuilt: BTreeSet::new(),
            errors_from: Source::Compiler,
        };
        let before = [
            warning("/w/a.rs", "field `x` is never read"),
            warning("/w/a.rs", "field `x` is never read"),
        ];
        let mut check = Check::new("/w");
        // Nothing is new before the warnings of the unchanged workspace are known.
        assert!(check.new_warnings(&outcome(before.to_vec())).is_empty());
        check.known_warnings = Some(count_warnings(&before));

        assert!(check.new_warnings(&outcome(before.to_vec())).is_empty());
        assert!(check.new_warnings(&outcome(Vec::new())).is_empty());
        // A third of the same kind, the same message in another file, and another message.
        let after = vec![
            before[0].clone(),
            before[1].clone(),
            warning("/w/a.rs", "field `x` is never read"),
            warning("/w/b.rs", "field `x` is never read"),
            warning("/w/a.rs", "field `y` is never read"),
        ];
        let new = check.new_warnings(&outcome(after));
        let files: Vec<(&str, &str)> = new
            .iter()
            .map(|w| (w.spans[0].file_name.to_str().unwrap(), w.message.as_str()))
            .collect();
        assert_eq!(
            files,
            [
                ("/w/a.rs", "field `x` is never read"),
                ("/w/b.rs", "field `x` is never read"),
                ("/w/a.rs", "field `y` is never read"),
            ]
        );
    }

    #[test]
    fn errors_are_read_and_everything_else_is_skipped() {
        let stdout = concat!(
            r#"{"reason":"compiler-artifact","package_id":"p","target":{"name":"x","kind":["lib"]},"filenames":["/t/debug/deps/libx-1a.rmeta"],"manifest_path":"/w/Cargo.toml","fresh":false}"#,
            "\n",
            r#"{"reason":"compiler-artifact","package_id":"p","target":{"name":"x","kind":["bin"]},"filenames":["/t/debug/deps/libx-2b.rmeta"],"manifest_path":"/w/Cargo.toml","fresh":false}"#,
            "\n",
            r#"{"reason":"compiler-artifact","filenames":[],"manifest_path":"/dep/Cargo.toml","fresh":true}"#,
            "\n",
            r#"{"reason":"compiler-message","message":{"message":"unused variable","code":{"code":"unused_variables"},"level":"warning","spans":[],"children":[]}}"#,
            "\n",
            r#"{"reason":"compiler-message","message":{"message":"unused import: `x::Y`","code":{"code":"unused_imports"},"level":"warning","spans":[],"children":[]}}"#,
            "\n",
            r#"{"reason":"compiler-message","message":{"message":"the trait bound `A: Clone` is not satisfied","code":{"code":"E0277","explanation":null},"level":"error","spans":[{"file_name":"src/lib.rs","byte_start":1,"byte_end":2,"line_start":3,"line_end":3,"column_start":5,"column_end":6,"is_primary":true,"text":[{"text":"    a.clone()","highlight_start":5,"highlight_end":6}],"label":"here","suggested_replacement":null,"expansion":null}],"children":[{"message":"consider this","code":null,"level":"help","spans":[],"children":[],"rendered":null}],"rendered":"error..."}}"#,
            "\n",
            "not json\n",
            r#"{"reason":"build-finished","success":false}"#,
            "\n",
        );
        let Parsed {
            errors,
            unused_imports,
            warnings,
            artifacts,
            rebuilt,
        } = parse(stdout);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code(), Some("unused_variables"));
        assert_eq!(unused_imports.len(), 1);
        assert_eq!(unused_imports[0].message, "unused import: `x::Y`");
        assert_eq!(errors[0].code(), Some("E0277"));
        assert_eq!(
            (errors[0].spans[0].byte_start, errors[0].spans[0].byte_end),
            (1, 2)
        );
        assert_eq!(
            artifacts,
            [
                (PathBuf::from("/t/debug/deps/libx-1a.rmeta"), true),
                (PathBuf::from("/t/debug/deps/libx-2b.rmeta"), false),
            ]
        );
        assert_eq!(rebuilt, BTreeSet::from([PathBuf::from("/w/Cargo.toml")]));
        assert_eq!(errors.len(), 1);
        let error = &errors[0];
        assert_eq!(error.spans[0].label.as_deref(), Some("here"));
        assert_eq!(error.spans[0].text[0].highlighted(), "a");
        assert_eq!(error.with_children().len(), 2);
    }

    #[test]
    fn a_repeated_error_is_kept_once() {
        let line = r#"{"reason":"compiler-message","message":{"message":"m","code":null,"level":"error","spans":[],"children":[]}}"#;
        assert_eq!(parse(&format!("{line}\n{line}\n")).errors.len(), 1);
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
    fn the_dependency_file_is_next_to_the_artifact() {
        assert_eq!(
            dep_info_of(Path::new("/t/debug/deps/libfoo-1a2b.rmeta")),
            Some("/t/debug/deps/foo-1a2b.d".into())
        );
        assert_eq!(
            dep_info_of(Path::new("/t/debug/examples/libdemo-1a2b.rmeta")),
            Some("/t/debug/examples/demo-1a2b.d".into())
        );
    }

    #[test]
    fn the_sources_of_a_dependency_file_are_read() {
        let text = "/t/deps/foo-1a.d: src/lib.rs src/my\\ mod.rs\n\n/t/deps/libfoo-1a.rmeta: src/lib.rs src/my\\ mod.rs\n\nsrc/lib.rs:\nsrc/my\\ mod.rs:\n\n# env-dep:X=1\n";
        assert_eq!(
            sources_in_dep_info(text),
            [PathBuf::from("src/lib.rs"), PathBuf::from("src/my mod.rs")]
        );
    }

    #[test]
    fn a_fixture_that_compiles_is_a_success() {
        let outcome = testutil::check("basic").run().unwrap();
        assert!(outcome.success);
        assert!(outcome.errors.is_empty());
    }

    #[test]
    fn the_files_of_every_target_are_compiled() {
        let fixture = crate::workspace::resolved(&testutil::fixture("targets")).unwrap();
        let outcome = testutil::check("targets").run().unwrap();
        let expected: BTreeSet<PathBuf> = ["src/lib.rs", "tests/it.rs", "examples/demo.rs"]
            .iter()
            .map(|file| fixture.join(file))
            .collect();
        assert_eq!(outcome.compiled, expected);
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
