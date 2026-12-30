//! Runs the built binary on copies of the fixtures.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A copy of a fixture in the system's temporary directory, deleted on drop. It is outside
/// this repository, so that git and cargo see it on its own.
struct Copy(PathBuf);

impl Copy {
    fn of(fixture: &str, label: &str) -> Copy {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(fixture);
        let unique = format!("cargo-underive-cli-{label}-{}", std::process::id());
        let to = std::env::temp_dir().join(unique);
        let _ = std::fs::remove_dir_all(&to);
        copy_dir(&from, &to);
        Copy(to)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.join(file)).unwrap()
    }

    /// Runs `cargo-underive` in the copy.
    fn underive(&self, args: &[&str]) -> Run {
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-underive"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        Run::from(output)
    }

    fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap();
        if path.is_dir() {
            if name != "target" {
                copy_dir(&path, &to.join(name));
            }
        } else {
            std::fs::copy(&path, to.join(name)).unwrap();
        }
    }
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl From<Output> for Run {
    fn from(output: Output) -> Run {
        Run {
            code: output.status.code().unwrap_or(-1),
            // The paths in the report have the platform's separator.
            stdout: String::from_utf8_lossy(&output.stdout).replace('\\', "/"),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

#[test]
fn a_report_lists_the_unused_derives_and_leaves_the_files_alone() {
    let copy = Copy::of("same-name", "report");
    let before = (copy.read("src/a.rs"), copy.read("src/b.rs"));
    let run = copy.underive(&["--allow-dirty"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "\
src/a.rs:1  Wire  Debug
src/b.rs:1  Wire  Debug, Clone

3 of 4 derives can be removed
"
    );
    assert!(
        run.stderr.contains("checking the workspace as it is"),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("4 candidate derives in 2 files"),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("round 1: 4 derives removed"),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("cargo underive --fix"),
        "{}",
        run.stderr
    );
    assert_eq!((copy.read("src/a.rs"), copy.read("src/b.rs")), before);
}

#[test]
fn quiet_prints_only_the_result() {
    let copy = Copy::of("same-name", "quiet");
    let run = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.stderr, "");
    assert!(run.stdout.ends_with("3 of 4 derives can be removed\n"));
}

#[test]
fn fix_removes_the_unused_derives_and_a_second_run_finds_none() {
    let copy = Copy::of("formatting", "fix");
    let fixed = copy.read("fixed/src/lib.rs");
    // Called the way cargo calls a subcommand.
    let run = copy.underive(&["underive", "--fix", "--allow-dirty"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.ends_with("removed 12 of 17 derives\n"),
        "{}",
        run.stdout
    );
    assert_eq!(copy.read("src/lib.rs"), fixed);

    let again = copy.underive(&["--allow-dirty"]);
    assert_eq!(again.code, 0, "{}", again.stderr);
    assert_eq!(again.stdout, "all 5 derives that were checked are used\n");
    assert_eq!(copy.read("src/lib.rs"), fixed);
}

#[test]
fn fix_removes_the_imports_that_are_left_unused() {
    let copy = Copy::of("imports", "imports-fix");
    let fixed = copy.read("fixed/src/lib.rs");
    let run = copy.underive(&["--fix", "--allow-dirty"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout
            .ends_with("removed 3 of 6 derives\nremoved 2 imports that were left unused\n"),
        "{}",
        run.stdout
    );
    assert_eq!(copy.read("src/lib.rs"), fixed);
}

#[test]
fn denied_warnings_do_not_hide_an_unused_derive() {
    // The fixture has `#![deny(warnings)]` and an unused import, so it does not pass a
    // plain `cargo check`, and removing its derives leaves more imports unused.
    let copy = Copy::of("imports", "imports-report");
    let before = copy.read("src/lib.rs");
    let run = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "\
src/lib.rs:14  Wire  Deserialize
src/lib.rs:24  Key   Eq, Hash

3 of 6 derives can be removed
"
    );
    assert_eq!(copy.read("src/lib.rs"), before);
}

#[test]
fn an_import_that_another_target_still_uses_is_kept() {
    // Without the derive, `Debug` is unused in the library and still used by its tests,
    // through `use super::*`. Removing the import would break the test target, so it
    // stays. `Hash` is used by nothing and goes.
    let copy = Copy::of("basic", "imports-kept");
    let source = "\
#![allow(dead_code)]
use std::fmt::Debug;
use std::hash::Hash;

#[derive(Debug, Hash)]
pub struct Plain(u8);

#[cfg(test)]
mod tests {
    use super::*;

    fn show(value: impl Debug) -> String {
        format!(\"{value:?}\")
    }
}
";
    std::fs::write(copy.path().join("src/lib.rs"), source).unwrap();
    let run = copy.underive(&["--fix", "--allow-dirty", "--quiet"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        copy.read("src/lib.rs"),
        source
            .replace("#[derive(Debug, Hash)]\n", "")
            .replace("use std::hash::Hash;\n", "")
    );
    assert!(
        run.stdout
            .ends_with("removed 2 of 2 derives\nremoved 1 import that was left unused\n"),
        "{}",
        run.stdout
    );
}

#[test]
fn a_workspace_with_features_is_compiled_with_all_of_them() {
    let copy = Copy::of("features", "features");
    let run = copy.underive(&["--allow-dirty"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stderr
            .contains("compiling with default features, and with all features\n"),
        "{}",
        run.stderr
    );
    // `Plain: Clone` is only used behind the feature, so it is not in the list.
    assert_eq!(
        run.stdout,
        "\
src/gated.rs:3  Inner  Clone, Hash, Eq
src/lib.rs:9    Plain  Debug
src/lib.rs:19   Extra  Clone

5 of 9 derives can be removed
"
    );
}

#[test]
fn a_requested_configuration_must_compile() {
    let copy = Copy::of("features", "features-missing");
    let run = copy.underive(&["--allow-dirty", "--features", "nothing-by-this-name"]);
    assert_eq!(run.code, 2);
    assert!(
        run.stderr
            .contains("does not compile as it is with features nothing-by-this-name"),
        "{}",
        run.stderr
    );
}

#[test]
fn cargo_toml_adds_check_configurations_and_the_command_line_adds_more() {
    let copy = Copy::of("features", "features-table");
    let manifest = copy.read("Cargo.toml");
    let with = |table: &str| {
        let text = format!("{manifest}\n[package.metadata.underive]\n{table}\n");
        std::fs::write(copy.path().join("Cargo.toml"), text).unwrap();
    };
    with("no-default-features = true");
    let run = copy.underive(&["--allow-dirty", "--features", "extra"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stderr.contains(
            "compiling with default features, and with all features, and with no default \
             features, and with features extra\n"
        ),
        "{}",
        run.stderr
    );
    assert!(
        run.stdout.ends_with("5 of 9 derives can be removed\n"),
        "{}",
        run.stdout
    );
    // The feature can be in the table as well, and is then compiled once.
    with("features = [[\"extra\"]]\nno-default-features = true");
    let both = copy.underive(&["--allow-dirty", "--features", "extra"]);
    assert_eq!(both.stderr, run.stderr);

    // A configuration of the table must compile, as one of the command line must.
    with("features = [[\"nothing-by-this-name\"]]");
    let missing = copy.underive(&["--allow-dirty"]);
    assert_eq!(missing.code, 2);
    assert!(
        missing
            .stderr
            .contains("does not compile as it is with features nothing-by-this-name"),
        "{}",
        missing.stderr
    );

    // One list is one compile: names alone are not a list of lists.
    with("features = [\"extra\"]");
    let flat = copy.underive(&["--allow-dirty"]);
    assert_eq!(flat.code, 2);
    assert!(
        flat.stderr.starts_with(
            "error: [package.metadata.underive] in Cargo.toml: invalid type: string \"extra\", \
             expected a sequence"
        ),
        "{}",
        flat.stderr
    );
}

#[test]
fn json_is_the_only_thing_on_standard_output() {
    let copy = Copy::of("features", "json");
    let before = copy.read("src/lib.rs");
    let run = copy.underive(&["--allow-dirty", "--json"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 1, "{}", run.stdout);
    let json = lines[0];
    assert!(
        json.starts_with(
            r#"{"candidates":9,"clippy":false,"configurations":["default features","all features"],"fixed":false,"imports_removed":0,"kept_for_warnings":[],"left_out_for_platform":[],"packages":["fixture-features"],"public_left_alone":0,"rounds":"#
        ),
        "{json}"
    );
    assert!(
        json.contains(r#"{"file":"src/gated.rs","line":3,"trait":"Clone","type":"Inner"}"#),
        "{json}"
    );
    assert_eq!(json.matches(r#""file":"#).count(), 5, "{json}");
    assert_eq!(copy.read("src/lib.rs"), before);

    // With nothing to check, it is still JSON.
    std::fs::write(copy.path().join("src/lib.rs"), "pub fn nothing() {}\n").unwrap();
    let empty = copy.underive(&["--allow-dirty", "--json", "--quiet"]);
    assert_eq!(empty.code, 0, "{}", empty.stderr);
    assert!(
        empty.stdout.contains(r#""candidates":0"#) && empty.stdout.contains(r#""unused":[]"#),
        "{}",
        empty.stdout
    );
}

#[test]
fn public_types_of_a_package_without_a_library_are_examined() {
    // `visibility` can be published. As a library, its `pub` types are left alone.
    let copy = Copy::of("visibility", "binary");
    let library = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(library.code, 1, "{}", library.stderr);
    assert!(!library.stdout.contains("Public"), "{}", library.stdout);

    let source = copy.read("src/lib.rs");
    std::fs::remove_file(copy.path().join("src/lib.rs")).unwrap();
    std::fs::write(
        copy.path().join("src/main.rs"),
        format!("{source}\nfn main() {{}}\n"),
    )
    .unwrap();
    let binary = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(binary.code, 1, "{}", binary.stderr);
    assert!(binary.stdout.contains("Public"), "{}", binary.stdout);
}

/// A platform other than the one the tests run on, if its standard library is installed.
fn another_platform() -> Option<(&'static str, &'static str)> {
    let (target, condition) = if cfg!(windows) {
        ("x86_64-unknown-linux-gnu", "unix")
    } else {
        ("x86_64-pc-windows-gnu", "windows")
    };
    let output = Command::new("rustc")
        .args(["--print", "target-libdir", "--target", target])
        .output()
        .ok()?;
    let libdir = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    (output.status.success() && libdir.is_dir()).then_some((target, condition))
}

#[test]
fn code_that_is_compiled_for_no_platform_that_is_checked_is_named() {
    let (here, elsewhere) = if cfg!(windows) {
        ("windows", "unix")
    } else {
        ("unix", "windows")
    };
    // What a run says, with the paths as they are written on Unix.
    let said = |run: &Run| run.stderr.replace('\\', "/");
    let copy = Copy::of("basic", "left-out");
    let source = format!(
        "#![allow(dead_code)]
#[derive(Clone, Hash)]
pub struct Plain(u8);

#[cfg({elsewhere})]
pub fn copy(plain: &Plain) -> Plain {{
    plain.clone()
}}

#[cfg({here})]
pub fn compiled() {{}}

#[cfg(all(
    {elsewhere},
    feature = \"none\",
))]
pub fn not_with_any_feature() {{}}

#[cfg(any({here}, feature = \"none\"))]
pub fn here_at_least() {{}}

#[cfg(test)]
mod tests {{}}
"
    );
    std::fs::write(copy.path().join("src/lib.rs"), source).unwrap();

    // It is said also when the run is quiet: the report is wrong for that code.
    let run = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stdout.contains("Plain  Clone, Hash"), "{}", run.stdout);
    let warning = format!(
        "warning: 2 places are compiled for no platform that is checked, so a derive that \
         only that code uses is reported as unused:\n    src/lib.rs:5  #[cfg({elsewhere})]\n    \
         src/lib.rs:13  #[cfg(all({elsewhere}, feature = \"none\"))]\n  to check that code, \
         name a target with `--target` or as `targets` in the `underive` table of \
         Cargo.toml;\n  to leave it out on purpose, name one with `--skip-target` or as \
         `skip-targets` there\n"
    );
    assert!(said(&run).contains(&warning), "{}", run.stderr);

    // The JSON has the places. The helper that runs it turns each `\` into a `/`.
    let json = copy.underive(&["--allow-dirty", "--json"]);
    let places = format!(
        r##""left_out_for_platform":[{{"condition":"#[cfg({elsewhere})]","file":"src/lib.rs","line":5}},{{"condition":"#[cfg(all({elsewhere}, feature = /"none/"))]","file":"src/lib.rs","line":13}}]"##
    );
    assert!(json.stdout.contains(&places), "{}", json.stdout);

    // A target that is skipped says that its code is left out on purpose. It need not be
    // installed.
    let skipped = if cfg!(windows) {
        "x86_64-unknown-freebsd"
    } else {
        "aarch64-pc-windows-msvc"
    };
    let run = copy.underive(&["--allow-dirty", "--skip-target", skipped]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(!run.stderr.contains("warning"), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("2 places are compiled only for a target that is skipped\n"),
        "{}",
        run.stderr
    );
    // The report is the same: nothing more is compiled.
    assert!(run.stdout.contains("Plain  Clone, Hash"), "{}", run.stdout);
    let json = copy.underive(&["--allow-dirty", "--json", "--skip-target", skipped]);
    assert!(
        json.stdout.contains(r#""left_out_for_platform":[]"#),
        "{}",
        json.stdout
    );
    // A target that does not have the code changes nothing.
    let other = if cfg!(windows) {
        "x86_64-pc-windows-gnu"
    } else {
        "x86_64-unknown-linux-gnu"
    };
    let run = copy.underive(&["--allow-dirty", "--skip-target", other]);
    assert!(said(&run).contains(&warning), "{}", run.stderr);
    // One that the compiler does not know is an error.
    let run = copy.underive(&["--allow-dirty", "--skip-target", "no-such-target"]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(
        run.stderr
            .contains("error: the compiler does not know the target `no-such-target` to skip"),
        "{}",
        run.stderr
    );

    // The same from Cargo.toml.
    let manifest = copy.read("Cargo.toml");
    let table = format!("[package.metadata.underive]\nskip-targets = [\"{skipped}\"]\n");
    std::fs::write(
        copy.path().join("Cargo.toml"),
        format!("{manifest}\n{table}"),
    )
    .unwrap();
    let run = copy.underive(&["--allow-dirty"]);
    assert!(!run.stderr.contains("warning"), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("2 places are compiled only for a target that is skipped\n"),
        "{}",
        run.stderr
    );

    // Without such code nothing is said.
    let plain = Copy::of("basic", "nothing-left-out");
    let run = plain.underive(&["--allow-dirty"]);
    assert!(!run.stderr.contains("for no platform"), "{}", run.stderr);
}

#[test]
fn a_target_shows_the_uses_of_another_platform() {
    let Some((target, condition)) = another_platform() else {
        eprintln!("skipped: no second target is installed");
        return;
    };
    // `Clone` is only used by code for the other platform.
    let copy = Copy::of("basic", "target");
    let source = format!(
        "#![allow(dead_code)]
#[derive(Clone, Hash)]
pub struct Plain(u8);

#[cfg({condition})]
pub fn copy(plain: &Plain) -> Plain {{
    plain.clone()
}}
"
    );
    std::fs::write(copy.path().join("src/lib.rs"), source).unwrap();

    let here = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(here.code, 1, "{}", here.stderr);
    assert!(
        here.stdout.contains("Plain  Clone, Hash"),
        "{}",
        here.stdout
    );
    assert!(here.stderr.contains("for no platform"), "{}", here.stderr);

    let both = copy.underive(&["--allow-dirty", "--target", target]);
    assert_eq!(both.code, 1, "{}", both.stderr);
    assert!(
        both.stderr.contains(&format!(
            "compiling with default features, and with default features for {target}\n"
        )),
        "{}",
        both.stderr
    );
    assert!(both.stdout.contains("Plain  Hash\n"), "{}", both.stdout);
    assert!(!both.stdout.contains("Clone"), "{}", both.stdout);
    assert!(!both.stderr.contains("for no platform"), "{}", both.stderr);

    // The same from Cargo.toml, so that nobody has to remember the flag.
    let manifest = copy.read("Cargo.toml");
    let table = format!("[package.metadata.underive]\ntargets = [\"{target}\"]\n");
    std::fs::write(
        copy.path().join("Cargo.toml"),
        format!("{manifest}\n{table}"),
    )
    .unwrap();
    let from_table = copy.underive(&["--allow-dirty"]);
    assert_eq!(from_table.code, 1, "{}", from_table.stderr);
    assert_eq!(from_table.stdout, both.stdout);
    // Naming it again on the command line adds nothing.
    let twice = copy.underive(&["--allow-dirty", "--target", target]);
    assert!(
        twice.stderr.contains(&format!(
            "compiling with default features, and with default features for {target}\n"
        )),
        "{}",
        twice.stderr
    );
}

#[test]
fn a_target_that_is_not_installed_is_an_error() {
    let copy = Copy::of("basic", "no-target");
    let run = copy.underive(&["--allow-dirty", "--target", "no-such-target"]);
    assert_eq!(run.code, 2);
    assert!(
        run.stderr
            .contains("does not compile as it is with default features for no-such-target"),
        "{}",
        run.stderr
    );
}

#[test]
fn verbose_shows_the_errors_that_were_not_read() {
    // A constant in a pattern needs a derived `PartialEq` on its type. The error names the
    // type and not the trait, in words that are not read.
    let copy = Copy::of("basic", "verbose");
    let source = "\
#![allow(dead_code)]
#[derive(PartialEq, Eq)]
pub struct Plain(u8);

const ONE: Plain = Plain(1);

pub fn is_one(plain: &Plain) -> bool {
    matches!(plain, &ONE)
}
";
    std::fs::write(copy.path().join("src/lib.rs"), source).unwrap();
    let run = copy.underive(&["--allow-dirty", "--verbose"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stderr.contains(
            "put back on a guess\n    not read: constant of non-structural type `Plain` in a \
             pattern (src"
        ),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("lib.rs:7)\n"), "{}", run.stderr);
    assert!(run.stdout.contains("Plain  Eq\n"), "{}", run.stdout);

    let quiet = copy.underive(&["--allow-dirty"]);
    assert!(!quiet.stderr.contains("not read"), "{}", quiet.stderr);
}

#[test]
fn a_tree_outside_git_is_refused() {
    let copy = Copy::of("basic", "no-git");
    let before = copy.read("src/lib.rs");
    let run = copy.underive(&[]);
    assert_eq!(run.code, 2);
    assert!(
        run.stderr.contains("not in a git repository"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("--allow-dirty"), "{}", run.stderr);
    assert_eq!(run.stdout, "");
    assert_eq!(copy.read("src/lib.rs"), before);
}

#[test]
fn a_dirty_tree_is_refused_and_a_clean_one_is_searched() {
    let copy = Copy::of("basic", "git");
    std::fs::write(copy.path().join(".gitignore"), "target\nCargo.lock\n").unwrap();
    copy.git(&["init", "--quiet"]);
    copy.git(&["add", "."]);
    copy.git(&["commit", "--quiet", "-m", "fixture"]);

    let clean = copy.underive(&[]);
    assert_eq!(clean.code, 1, "{}", clean.stderr);
    assert!(
        clean.stdout.ends_with("7 of 19 derives can be removed\n"),
        "{}",
        clean.stdout
    );

    let source = copy.read("src/lib.rs");
    std::fs::write(
        copy.path().join("src/lib.rs"),
        format!("{source}\n// edited\n"),
    )
    .unwrap();
    let dirty = copy.underive(&[]);
    assert_eq!(dirty.code, 2);
    assert!(
        dirty.stderr.contains("1 uncommitted changes"),
        "{}",
        dirty.stderr
    );
    assert_eq!(dirty.stdout, "");
}

#[test]
fn a_workspace_that_does_not_compile_is_refused() {
    let copy = Copy::of("basic", "broken");
    let source = format!(
        "{}\nfn broken() -> u8 {{ \"text\" }}\n",
        copy.read("src/lib.rs")
    );
    std::fs::write(copy.path().join("src/lib.rs"), &source).unwrap();
    let run = copy.underive(&["--allow-dirty"]);
    assert_eq!(run.code, 2);
    assert!(
        run.stderr.contains("does not compile as it is"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("mismatched types"), "{}", run.stderr);
    assert_eq!(copy.read("src/lib.rs"), source);
}

#[test]
fn the_manifest_path_picks_the_workspace() {
    let copy = Copy::of("visibility", "manifest-path");
    let manifest = copy.path().join("Cargo.toml");
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-underive"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["--allow-dirty", "--quiet", "--manifest-path"])
        .arg(&manifest)
        .output()
        .unwrap();
    let run = Run::from(output);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stdout.ends_with("3 of 4 derives can be removed\n"),
        "{}",
        run.stdout
    );
    // Outside the workspace, paths are shown from its root.
    assert!(run.stdout.starts_with("src/lib.rs:"), "{}", run.stdout);
}

#[test]
fn a_derive_whose_removal_leaves_a_new_warning_is_kept_and_listed() {
    let copy = Copy::of("warnings", "warnings");
    let before = copy.read("src/lib.rs");
    let run = copy.underive(&["--allow-dirty"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "\
src/lib.rs:6   Order  Debug
src/lib.rs:14  Row    Debug, Default
src/lib.rs:21  Shown  Clone
src/lib.rs:28  Stale  Clone
src/lib.rs:36  Mode   Hash

6 of 10 derives can be removed

4 derives are kept because the compiler warns without them:
src/lib.rs:6   Order  Clone      call to `.clone()` on a reference in this situation does nothing
src/lib.rs:14  Row    PartialEq  field `name` is never read
src/lib.rs:21  Shown  Debug      type does not implement `Debug`; consider adding `#[derive(Debug)]` or a manual implementation
src/lib.rs:36  Mode   Default    variant `Fast` is never constructed
"
    );
    assert!(
        run.stderr
            .contains("round 1: 10 derives removed, 4 new warnings, 4 derives put back"),
        "{}",
        run.stderr
    );
    assert_eq!(copy.read("src/lib.rs"), before);

    // After `--fix` the compiler says what it said before, and no more. The lines are read
    // as text, so they are asked for without colour, whatever the environment asks for.
    let warnings = |copy: &Copy| {
        let output = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
            .current_dir(copy.path())
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .args(["check", "--all-targets", "--message-format=short"])
            .args(["--color", "never"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let mut lines: Vec<String> = stderr
            .lines()
            .filter_map(|line| line.split_once(": warning: "))
            .map(|(_, message)| message.to_owned())
            .collect();
        lines.sort();
        lines
    };
    let warned = warnings(&copy);
    assert_eq!(warned, ["field `spare` is never read"]);
    let fixed = copy.underive(&["--fix", "--allow-dirty", "--quiet"]);
    assert_eq!(fixed.code, 0, "{}", fixed.stderr);
    assert_eq!(warnings(&copy), warned);
}

#[test]
fn skip_and_only_choose_the_traits_that_are_checked() {
    let copy = Copy::of("basic", "select");
    let before = copy.read("src/lib.rs");
    let run = copy.underive(&["--allow-dirty", "--skip", "Debug,Eq", "--skip", "Copy"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "\
src/lib.rs:10  Inner   Default
src/lib.rs:21  Pt      Default
src/lib.rs:27  Unused  Clone

3 of 12 derives can be removed
"
    );
    assert!(
        run.stderr.starts_with("not checking Debug, Copy and Eq\n"),
        "{}",
        run.stderr
    );

    let only = copy.underive(&["--allow-dirty", "--only", "Clone", "--json"]);
    assert_eq!(only.code, 1, "{}", only.stderr);
    assert!(
        only.stdout.contains(r#""candidates":5,"#),
        "{}",
        only.stdout
    );
    assert!(
        only.stdout.contains(r#""traits":["Clone"],"#),
        "{}",
        only.stdout
    );
    assert_eq!(
        only.stdout.matches(r#""file":"#).count(),
        1,
        "{}",
        only.stdout
    );
    assert!(
        only.stderr.starts_with("checking only Clone\n"),
        "{}",
        only.stderr
    );

    // A name that is not a trait is refused before anything is compiled.
    let unknown = copy.underive(&["--allow-dirty", "--skip", "Debgu"]);
    assert_eq!(unknown.code, 2);
    assert!(
        unknown
            .stderr
            .starts_with("error: `Debgu` is not a trait that is checked; those are Debug, Clone,"),
        "{}",
        unknown.stderr
    );
    let both = copy.underive(&["--allow-dirty", "--skip", "Debug", "--only", "Clone"]);
    assert_eq!(both.code, 2);
    assert!(
        both.stderr.contains("cannot be used with"),
        "{}",
        both.stderr
    );
    assert_eq!(copy.read("src/lib.rs"), before);
}

#[test]
fn cargo_toml_chooses_the_traits_and_the_command_line_takes_its_place() {
    let copy = Copy::of("basic", "settings");
    let manifest = copy.read("Cargo.toml");
    let with = |table: &str| {
        std::fs::write(
            copy.path().join("Cargo.toml"),
            format!("{manifest}\n{table}"),
        )
        .unwrap();
    };
    with("[package.metadata.underive]\nskip = [\"Debug\", \"Eq\", \"Copy\"]\n");
    let run = copy.underive(&["--allow-dirty"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stdout.ends_with("3 of 12 derives can be removed\n"),
        "{}",
        run.stdout
    );
    assert!(
        run.stderr
            .starts_with("not checking Debug, Copy and Eq, as [package.metadata.underive] says\n"),
        "{}",
        run.stderr
    );

    let all = copy.underive(&["--allow-dirty", "--all-traits"]);
    assert!(
        all.stdout.ends_with("7 of 19 derives can be removed\n"),
        "{}",
        all.stdout
    );
    assert!(
        all.stderr.starts_with("checking the workspace"),
        "{}",
        all.stderr
    );
    let only = copy.underive(&["--allow-dirty", "--only", "Debug"]);
    assert!(
        only.stdout.ends_with("4 of 5 derives can be removed\n"),
        "{}",
        only.stdout
    );
    assert!(
        only.stderr.starts_with("checking only Debug\n"),
        "{}",
        only.stderr
    );

    for (table, error) in [
        (
            "skp = [\"Debug\"]",
            "unknown field `skp`, expected one of `skip`, `only`, `clippy`, `features`, \
             `no-default-features`, `targets`, `skip-targets`",
        ),
        (
            "skip = [\"Debgu\"]",
            "`Debgu` is not a trait that is checked; those are Debug",
        ),
        (
            "skip = [\"Debug\"]\nonly = [\"Eq\"]",
            "`skip` and `only` cannot both be given",
        ),
    ] {
        with(&format!("[package.metadata.underive]\n{table}\n"));
        let run = copy.underive(&["--allow-dirty"]);
        assert_eq!(run.code, 2, "{table}");
        let expected = format!("error: [package.metadata.underive] in Cargo.toml: {error}");
        assert!(run.stderr.starts_with(&expected), "{}", run.stderr);
    }
}

#[test]
fn a_workspace_has_its_settings_in_the_workspace_table() {
    let copy = Copy::of("workspace", "ws-settings");
    let append = |file: &str, text: &str| {
        let path = copy.path().join(file);
        let before = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, format!("{before}\n{text}")).unwrap();
    };
    append(
        "Cargo.toml",
        "[workspace.metadata.underive]\nonly = [\"Clone\"]\n",
    );
    append(
        "shared/Cargo.toml",
        "[package.metadata.underive]\nskip = [\"Clone\"]\n",
    );
    let run = copy.underive(&["--allow-dirty"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "\
app/src/main.rs:9    Order  Clone
core/src/lib.rs:8    Cache  Clone
shared/src/lib.rs:5  Key    Clone

3 of 3 derives can be removed
",
        "{}",
        run.stderr
    );
    let stderr = run.stderr.replace('\\', "/");
    assert!(
        stderr.starts_with(
            "warning: shared/Cargo.toml: [package.metadata.underive] is not read; the settings \
             of a workspace are in [workspace.metadata.underive]\n\
             checking only Clone, as [workspace.metadata.underive] says\n"
        ),
        "{stderr}"
    );
}

#[test]
fn a_keep_comment_keeps_its_derives_through_fix() {
    let copy = Copy::of("basic", "keep");
    let source = copy.read("src/lib.rs");
    let unused = "#[derive(Debug, Clone)]\npub struct Unused {";
    let point = "#[derive(Debug, Clone, Copy, PartialEq, Default)]\npub struct Pt {";
    assert!(source.contains(unused) && source.contains(point));
    let marked = source
        .replace(unused, &format!("// underive: keep Clone, Hash\n{unused}"))
        .replace(point, &point.replace(")]", ")] // underive: keep"))
        + "\n// underive: keep\nfn nothing() {}\n";
    std::fs::write(copy.path().join("src/lib.rs"), &marked).unwrap();

    let run = copy.underive(&["--fix", "--allow-dirty"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "\
src/lib.rs:7   Id      Debug
src/lib.rs:10  Inner   Default
src/lib.rs:15  Outer   Debug
src/lib.rs:28  Unused  Debug

removed 4 of 13 derives
"
    );
    let stderr = run.stderr.replace('\\', "/");
    assert!(
        stderr.starts_with(
            "warning: src/lib.rs:27: the keep comment names `Hash`, which this attribute does \
             not derive\n\
             warning: src/lib.rs:51: this keep comment is not on a derive attribute; write it \
             on the line above `#[derive(...)]` or at the end of that line\n"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains("\n6 derives have a keep comment\n"),
        "{stderr}"
    );
    let fixed = copy.read("src/lib.rs");
    assert!(
        fixed.contains("// underive: keep Clone, Hash\n#[derive(Clone)]\npub struct Unused {"),
        "{fixed}"
    );
    assert!(
        fixed.contains(&point.replace(")]", ")] // underive: keep")),
        "{fixed}"
    );
}

/// Whether clippy is installed for the toolchain the tests run with.
fn clippy_is_installed() -> bool {
    Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
        .args(["clippy", "--version"])
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn clippy_keeps_a_derive_that_only_clippy_asks_for() {
    let copy = Copy::of("clippy", "clippy");
    let plain = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(plain.code, 1, "{}", plain.stderr);
    assert_eq!(
        plain.stdout,
        "\
src/lib.rs:7   Px     Clone, Copy
src/lib.rs:17  Label  Clone
src/lib.rs:22  Unit   Eq
src/lib.rs:27  Mark   Clone, Copy

6 of 8 derives can be removed
"
    );
    if !clippy_is_installed() {
        eprintln!("skipped: clippy is not installed for this toolchain");
        return;
    }

    // The same from the command line and from Cargo.toml.
    let manifest = copy.read("Cargo.toml");
    for arguments in [&["--allow-dirty", "--clippy"][..], &["--allow-dirty"]] {
        let run = copy.underive(arguments);
        assert_eq!(run.code, 1, "{}", run.stderr);
        assert!(
            run.stdout.starts_with(
                "\
src/lib.rs:17  Label  Clone

1 of 8 derives can be removed

5 derives are kept because the compiler or clippy warns without them:
src/lib.rs:7   Px    Clone, Copy  "
            ),
            "{}\n{}",
            run.stdout,
            run.stderr
        );
        for kept in [
            "src/lib.rs:22  Unit  Eq   ",
            "src/lib.rs:27  Mark  Clone, Copy  ",
        ] {
            assert!(run.stdout.contains(kept), "{}", run.stdout);
        }
        assert!(
            run.stderr
                .starts_with("checking the workspace as it is, with clippy\n"),
            "{}",
            run.stderr
        );
        // The warning says which type it is about, so no round has to guess.
        assert!(!run.stderr.contains("no derive"), "{}", run.stderr);
        let table = "[package.metadata.underive]\nclippy = true\n";
        std::fs::write(
            copy.path().join("Cargo.toml"),
            format!("{manifest}\n{table}"),
        )
        .unwrap();
    }

    // After `--fix`, clippy has nothing to say.
    let fixed = copy.underive(&["--fix", "--allow-dirty", "--quiet"]);
    assert_eq!(fixed.code, 0, "{}", fixed.stderr);
    let source = copy.read("src/lib.rs");
    for kept in [
        "#[derive(Clone, Copy)]\npub(crate) struct Px(u32);",
        "#[derive(PartialEq, Eq)]\npub struct Unit(pub u8);",
        "#[derive(Clone, Copy)]\nstruct Mark(u8);",
    ] {
        assert!(source.contains(kept), "{source}");
    }
    let output = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
        .current_dir(copy.path())
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .args(["clippy", "--all-targets", "--message-format=short"])
        .args(["--color", "never"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains(": warning: "), "{stderr}");
}

/// Puts a doc test at the top of the fixture's library.
fn with_doc_test(copy: &Copy, lines: &[&str]) -> String {
    let mut source = String::from("//! ```\n");
    for line in lines {
        source.push_str(&format!("//! {line}\n"));
    }
    source.push_str("//! ```\n//!\n");
    source.push_str(&copy.read("src/lib.rs"));
    std::fs::write(copy.path().join("src/lib.rs"), &source).unwrap();
    source
}

#[test]
fn a_derive_that_only_a_doc_test_uses_is_used_and_no_doc_test_is_run() {
    let copy = Copy::of("doc-tests", "doc-tests");
    // A doc test that leaves a file behind when it runs.
    let before = with_doc_test(
        &copy,
        &[r#"std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/ran"), "").unwrap();"#],
    );
    let run = copy.underive(&["--allow-dirty"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "\
src/lib.rs:17  Point   Eq, Hash
src/lib.rs:28  Limits  Clone
src/lib.rs:38  Rank    Clone
src/lib.rs:42  Mode    Debug

5 of 10 derives can be removed
"
    );
    assert!(
        run.stderr.contains("compiling the doc tests as they are"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("in the doc tests, "), "{}", run.stderr);
    assert!(!copy.path().join("ran").exists(), "a doc test was run");
    assert_eq!(copy.read("src/lib.rs"), before);
}

#[test]
fn doc_tests_that_do_not_compile_leave_the_public_types_of_a_library_alone() {
    let copy = Copy::of("doc-tests", "doc-tests-broken");
    let before = with_doc_test(&copy, &[r#"let number: u8 = "text";"#]);
    let run = copy.underive(&["--allow-dirty"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    // Every candidate of the fixture is on a public type of its library.
    assert_eq!(run.stdout, "there are no derives to check\n");
    assert!(
        run.stderr
            .contains("warning: the doc tests do not compile as they are"),
        "{}",
        run.stderr
    );
    assert_eq!(copy.read("src/lib.rs"), before);
}

/// A signal that asks the process to end, as a cancelled CI job or `timeout` sends it, is
/// not Ctrl-C: it reaches this process only, and cargo goes on compiling.
#[cfg(unix)]
#[test]
fn a_termination_signal_stops_cargo_and_puts_the_files_back() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let copy = Copy::of("same-name", "sigterm");
    let before = (copy.read("src/a.rs"), copy.read("src/b.rs"));
    std::fs::copy(copy.path().join("src/a.rs"), copy.path().join("a.original")).unwrap();

    // A cargo that hangs in the first compile of edited source. It says so in a file, and
    // it would hang for longer than the test waits.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let script = copy.path().join("hanging-cargo");
    let text = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = check ] && ! cmp -s src/a.rs a.original; then\n\
         : > hanging\n\
         exec sleep 120\n\
         fi\n\
         exec '{cargo}' \"$@\"\n"
    );
    std::fs::write(&script, text).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_cargo-underive"))
        .current_dir(copy.path())
        .arg("--allow-dirty")
        .env("CARGO", &script)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let wait_for = |what: &str, done: &mut dyn FnMut() -> bool| {
        let started = Instant::now();
        while !done() {
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "waited too long for {what}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    wait_for("the compile of the edited source", &mut || {
        copy.path().join("hanging").exists()
    });
    assert_ne!(copy.read("src/a.rs"), before.0);

    let kill = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    let mut status = None;
    wait_for("the process to end", &mut || {
        status = child.try_wait().unwrap();
        status.is_some()
    });
    assert_eq!(status.unwrap().code(), Some(130));
    assert_eq!((copy.read("src/a.rs"), copy.read("src/b.rs")), before);
}

/// A cargo that runs `at` (a line of shell) before the compile with this number, counted
/// from 1, and then goes on as cargo. `$PPID` is cargo-underive.
#[cfg(unix)]
fn scripted_cargo(copy: &Copy, number: usize, at: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let script = copy.path().join("scripted-cargo");
    let count = copy.path().join("compiles");
    let _ = std::fs::remove_file(&count);
    let text = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = check ]; then\n\
         echo x >> '{count}'\n\
         if [ $(wc -l < '{count}') -eq {number} ]; then\n\
         {at}\n\
         fi\n\
         fi\n\
         exec '{cargo}' \"$@\"\n",
        count = count.display()
    );
    std::fs::write(&script, text).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

#[cfg(unix)]
fn underive_with(copy: &Copy, cargo: &Path, args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-underive"))
        .current_dir(copy.path())
        .args(args)
        .env("CARGO", cargo)
        .output()
        .unwrap();
    Run::from(output)
}

#[cfg(unix)]
#[test]
fn the_run_after_a_killed_one_puts_the_files_back() {
    let copy = Copy::of("basic", "sigkill");
    let source = format!("{}\n// not committed\n", copy.read("src/lib.rs"));
    std::fs::write(copy.path().join("src/lib.rs"), &source).unwrap();
    // The second compile is the first one of edited source.
    let cargo = scripted_cargo(&copy, 2, "kill -KILL $PPID; exit 1");
    let killed = underive_with(&copy, &cargo, &["--allow-dirty"]);
    assert_eq!(killed.code, -1, "{}", killed.stderr);
    assert_ne!(copy.read("src/lib.rs"), source);

    // It is said also with `--quiet`, and the run then finds what it always finds.
    let next = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(copy.read("src/lib.rs"), source);
    assert!(
        next.stderr.contains("an earlier run was killed") && next.stderr.contains("src/lib.rs"),
        "{}",
        next.stderr
    );
    assert!(
        next.stdout.ends_with("7 of 19 derives can be removed\n"),
        "{}",
        next.stdout
    );
    let last = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(last.stderr, "");

    // A file that was changed after the kill is left, and the run stops and says so.
    let cargo = scripted_cargo(&copy, 2, "kill -KILL $PPID; exit 1");
    underive_with(&copy, &cargo, &["--allow-dirty"]);
    let mine = format!("{}// after the kill\n", copy.read("src/lib.rs"));
    std::fs::write(copy.path().join("src/lib.rs"), &mine).unwrap();
    let stopped = copy.underive(&["--allow-dirty"]);
    assert_eq!(stopped.code, 2, "{}", stopped.stderr);
    assert_eq!(copy.read("src/lib.rs"), mine);
    let saved = stopped.stderr.trim_end().rsplit(" is in ").next().unwrap();
    assert_eq!(std::fs::read_to_string(saved).unwrap(), source);
}

#[cfg(unix)]
#[test]
fn a_file_that_is_saved_during_the_run_is_not_written_over() {
    // During the first compile of edited source, and during the last compile of all.
    for (label, number) in [("saved-first", 2), ("saved-last", 3)] {
        let copy = Copy::of("basic", label);
        let before = copy.read("src/lib.rs");
        let cargo = scripted_cargo(&copy, number, "echo '// my work' >> src/lib.rs");
        let run = underive_with(&copy, &cargo, &["--allow-dirty"]);
        assert_eq!(run.code, 2, "{}", run.stderr);
        assert_eq!(run.stdout, "");
        assert!(copy.read("src/lib.rs").ends_with("// my work\n"), "{label}");
        assert!(
            run.stderr.contains("was changed by something else"),
            "{}",
            run.stderr
        );
        let saved = run.stderr.trim_end().rsplit(" is in ").next().unwrap();
        assert_eq!(std::fs::read_to_string(saved).unwrap(), before);
    }
}

#[cfg(unix)]
#[test]
fn an_interrupt_during_the_import_cleanup_leaves_the_imports() {
    let copy = Copy::of("basic", "imports-interrupted");
    let source = "\
#![allow(dead_code)]
use std::fmt::Debug;

#[derive(Debug)]
pub struct Plain(u8);
";
    std::fs::write(copy.path().join("src/lib.rs"), source).unwrap();
    // The compiles: as it is, without the derive, for the warnings, without the import.
    let cargo = scripted_cargo(
        &copy,
        4,
        "cp src/lib.rs cut.rs; kill -INT $PPID; exec sleep 60",
    );
    let run = underive_with(&copy, &cargo, &["--allow-dirty", "--fix"]);
    assert_eq!(run.code, 130, "{}", run.stderr);
    assert!(!copy.read("cut.rs").contains("use std::fmt::Debug;"));
    assert!(
        run.stderr
            .contains("the derives are removed, but not the unused imports: interrupted"),
        "{}",
        run.stderr
    );
    let fixed = source.replace("#[derive(Debug)]\n", "");
    assert_eq!(copy.read("src/lib.rs"), fixed);
    // That is where the run ended, and not something to undo.
    let next = copy.underive(&["--allow-dirty", "--quiet"]);
    assert_eq!(next.stderr, "");
    assert_eq!(copy.read("src/lib.rs"), fixed);
}

#[test]
fn a_member_outside_the_root_must_be_clean_too() {
    let copy = Copy::of("basic", "outside");
    let member = copy.path().join("member");
    let root = copy.path().join("root");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(member.join("src")).unwrap();
    let manifest = |name: &str, rest: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{rest}")
    };
    let workspace = "[workspace]\nmembers = [\"../member\"]\n";
    std::fs::write(root.join("Cargo.toml"), manifest("root", workspace)).unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    let in_root = manifest("member", "workspace = \"../root\"\n");
    std::fs::write(member.join("Cargo.toml"), in_root).unwrap();
    let source = "#[derive(Clone)]\nstruct A;\nfn main() {\n    let _ = A;\n}\n";
    std::fs::write(member.join("src/main.rs"), source).unwrap();
    std::fs::write(copy.path().join(".gitignore"), "target\nCargo.lock\n").unwrap();
    copy.git(&["init", "--quiet"]);
    copy.git(&["add", "."]);
    copy.git(&["commit", "--quiet", "-m", "fixture"]);

    let underive = || {
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-underive"))
            .current_dir(&root)
            .output()
            .unwrap();
        Run::from(output)
    };
    let clean = underive();
    assert_eq!(clean.code, 1, "{}", clean.stderr);
    std::fs::write(member.join("src/main.rs"), format!("{source}// edited\n")).unwrap();
    let dirty = underive();
    assert_eq!(dirty.code, 2, "{}", dirty.stderr);
    assert!(
        dirty.stderr.contains("1 uncommitted changes in "),
        "{}",
        dirty.stderr
    );
}

#[test]
fn a_derive_that_a_compile_cannot_judge_is_left_alone_and_named() {
    let copy = Copy::of("other-answers", "left-alone");
    let run = copy.underive(&["--fix", "--allow-dirty"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let source = copy.read("src/lib.rs");
    assert!(source.contains("#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]"));
    assert!(source.contains("#[derive(Debug, serde::Serialize, serde::Deserialize, thiserror"));
    // `#[serde(...)]` stays on `Shared` and goes from `Alone`.
    assert_eq!(source.matches("rename_all = ").count(), 1);
    let lines: Vec<&str> = run
        .stderr
        .lines()
        .filter(|line| line.contains("left alone"))
        .collect();
    assert_eq!(lines.len(), 2, "{}", run.stderr);
    assert!(lines[0].starts_with("6 derives are left alone") && lines[0].ends_with(": Item"));
    assert!(lines[1].starts_with("2 derives are left alone") && lines[1].ends_with(": Shared"));

    // Traits that are not checked are not counted.
    let only = copy.underive(&["--only", "Hash", "--allow-dirty"]);
    assert!(
        only.stderr.contains("1 derive is left alone"),
        "{}",
        only.stderr
    );
}

#[test]
fn a_type_in_a_block_that_is_not_compiled_is_not_reported() {
    let copy = Copy::of("basic", "cfg-block");
    let source = "\
#[cfg(not(all()))]
pub fn never() {}

pub fn f() {
    #[cfg(not(all()))]
    {
        #[derive(Clone)]
        struct Gone;
        let _ = Gone.clone();
    }
}
";
    std::fs::write(copy.path().join("src/lib.rs"), source).unwrap();
    let run = copy.underive(&["--allow-dirty"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, "there are no derives to check\n");
}

#[test]
fn the_derives_on_the_public_types_of_a_library_are_counted() {
    let copy = Copy::of("visibility", "public-count");
    let run = copy.underive(&["--allow-dirty", "--json"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stderr.contains(
            "4 derives are left alone, since a public type of a library may be used outside"
        ),
        "{}",
        run.stderr
    );
    assert!(
        run.stdout.contains(r#""public_left_alone":4"#),
        "{}",
        run.stdout
    );
    // Only the traits that are checked count.
    let only = copy.underive(&["--allow-dirty", "--only", "Clone"]);
    assert!(
        only.stderr.contains("2 derives are left alone"),
        "{}",
        only.stderr
    );

    // With `publish = false` they are checked, and there is nothing to say.
    let manifest = copy.read("Cargo.toml");
    let closed = manifest.replace("[package]\n", "[package]\npublish = false\n");
    std::fs::write(copy.path().join("Cargo.toml"), closed).unwrap();
    let run = copy.underive(&["--allow-dirty"]);
    assert!(!run.stderr.contains("left alone"), "{}", run.stderr);
}

#[test]
fn a_package_narrows_what_is_checked_and_not_what_is_compiled() {
    let copy = Copy::of("workspace", "package");
    let app = copy.read("app/src/main.rs");
    let core = copy.read("core/src/lib.rs");

    // `Hash`, `PartialEq` and `Eq` of `Key` are used in `app` only.
    let run = copy.underive(&["--allow-dirty", "-p", "fixture-ws-shared", "--json"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stderr.starts_with(
            "checking only the derives of fixture-ws-shared; the whole workspace is compiled\n"
        ),
        "{}",
        run.stderr
    );
    // `Price` is in `core`, so its derives are not counted.
    assert!(!run.stderr.contains("left alone"), "{}", run.stderr);
    for part in [
        r#""candidates":5,"#,
        r#""packages":["fixture-ws-shared"],"public_left_alone":0,"#,
        r#""unused":[{"file":"shared/src/lib.rs","line":5,"trait":"Debug","type":"Key"},{"file":"shared/src/lib.rs","line":5,"trait":"Clone","type":"Key"}]"#,
    ] {
        assert!(run.stdout.contains(part), "{part}\n{}", run.stdout);
    }

    let two = ["-p", "fixture-ws-shared", "--package", "fixture-ws-core"];
    let run = copy.underive(&[&["--allow-dirty", "--fix"], &two[..]].concat());
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stderr
            .contains("the derives of fixture-ws-core, fixture-ws-shared;"),
        "{}",
        run.stderr
    );
    assert!(
        copy.read("shared/src/lib.rs")
            .contains("#[derive(Hash, PartialEq, Eq)]")
    );
    assert_ne!(copy.read("core/src/lib.rs"), core);
    assert_eq!(copy.read("app/src/main.rs"), app);

    let run = copy.underive(&["--allow-dirty", "-p", "shared"]);
    assert_eq!(run.code, 2);
    assert_eq!(
        run.stderr,
        "error: `shared` is not a package of this workspace; those are fixture-ws-app, \
         fixture-ws-core, fixture-ws-shared\n"
    );
}

#[test]
fn a_derive_that_only_an_unchecked_package_needs_for_its_own_is_kept() {
    let copy = Copy::of("workspace", "package-needs");
    // `Debug` of `Key` is now needed by the `Debug` of a type in `app` that nothing uses.
    let app = copy.read("app/src/main.rs");
    let holder = "#[derive(Debug)]\nstruct Holder(Key);\n\nfn main() {";
    std::fs::write(
        copy.path().join("app/src/main.rs"),
        app.replace("fn main() {", holder),
    )
    .unwrap();
    let all = copy.underive(&["--allow-dirty", "--quiet"]);
    assert!(
        all.stdout.contains("Key     Debug, Clone\n"),
        "{}",
        all.stdout
    );
    let one = copy.underive(&["--allow-dirty", "--quiet", "-p", "fixture-ws-shared"]);
    assert!(one.stdout.contains("Key  Clone\n"), "{}", one.stdout);
}
