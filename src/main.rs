//! `cargo underive`: find the derives that nothing uses, and remove them.

mod attribute;
mod check;
mod configure;
mod edit;
mod files;
mod imports;
mod platform;
mod report;
mod scan;
mod select;
mod solve;
#[cfg(test)]
mod testutil;
mod workspace;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use clap::Parser;

use crate::check::{Check, Outcome, Source};
use crate::files::Files;
use crate::select::Selection;
use crate::solve::{Round, Step};
use crate::workspace::{
    Build, BuildError, Candidate, DeriveId, LeftAlone, Location, Tree, Workspace,
};

/// Find the derives that nothing uses, and remove them.
///
/// Every candidate derive is removed and the workspace is compiled; the derives the
/// compiler asks for are put back, until it compiles. What is still removed is unused.
/// The source files are edited in place while this runs and are put back at the end,
/// unless --fix is given.
#[derive(Parser)]
#[command(name = "cargo-underive", bin_name = "cargo underive", version)]
struct Args {
    /// Remove the unused derives from the source files.
    #[arg(long)]
    fix: bool,

    /// Run even when the working tree has uncommitted changes or is not in git.
    #[arg(long)]
    allow_dirty: bool,

    /// The Cargo.toml of the workspace to search. The default is the one of the
    /// current directory.
    #[arg(long, value_name = "PATH")]
    manifest_path: Option<PathBuf>,

    /// Check the derives of this package and no others. The whole workspace is still
    /// compiled, since the other packages may use them. May be given more than once.
    #[arg(long, short, value_name = "NAME")]
    package: Vec<String>,

    /// Also compile with these features, as one more check configuration. A derive is
    /// unused only if the workspace compiles without it in every configuration. The
    /// default features are always compiled, and so are all features together when the
    /// workspace has any. May be given more than once.
    #[arg(long, value_name = "FEATURES")]
    features: Vec<String>,

    /// Also compile without the default features, as one more check configuration.
    #[arg(long)]
    no_default_features: bool,

    /// Also compile for this platform, such as x86_64-pc-windows-msvc, so that uses under
    /// `#[cfg(windows)]` and the like are seen. The target must be installed
    /// (`rustup target add`). May be given more than once.
    #[arg(long, value_name = "TRIPLE")]
    target: Vec<String>,

    /// Say that the code for this platform, such as x86_64-unknown-freebsd, is left out on
    /// purpose, so that the run does not warn about it. The target need not be installed.
    /// May be given more than once.
    #[arg(long, value_name = "TRIPLE")]
    skip_target: Vec<String>,

    /// Leave the derives of these traits alone, such as Debug,Eq,Copy. May be given more
    /// than once. Takes the place of what Cargo.toml says.
    #[arg(long, value_name = "TRAITS", conflicts_with = "only")]
    skip: Vec<String>,

    /// Check the derives of these traits and no others, such as Serialize,Deserialize. May
    /// be given more than once. Takes the place of what Cargo.toml says.
    #[arg(long, value_name = "TRAITS")]
    only: Vec<String>,

    /// Check the derives of every trait, whatever Cargo.toml says.
    #[arg(long, conflicts_with_all = ["skip", "only"])]
    all_traits: bool,

    /// Compile with clippy, so that a derive is also kept when the workspace compiles
    /// without it only with a new warning of clippy. Cargo.toml can ask for it as well.
    #[arg(long)]
    clippy: bool,

    /// Print the result as JSON.
    #[arg(long)]
    json: bool,

    /// Print only the result.
    #[arg(long, short, conflicts_with = "verbose")]
    quiet: bool,

    /// Also print the compiler errors that a round could not read. A round that cannot
    /// read its errors has to guess, which takes more compiles; these are worth reporting.
    #[arg(long, short)]
    verbose: bool,
}

/// What the run found, as an exit code: 0 for nothing unused or fixed, 1 for unused derives
/// that were only reported, 2 for an error.
fn main() -> ExitCode {
    // In place of a doc test (ADR-0007): the doc test is not run. This comes first, since
    // the wrapper's variable is set for everything cargo starts.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == check::RUNNER_ARG)
    {
        return ExitCode::SUCCESS;
    }
    if std::env::var_os(check::WRAPPER_ENV).is_some() {
        return compile_with_capped_lints();
    }
    // cargo runs `cargo-underive underive ...`.
    let mut argv: Vec<_> = std::env::args_os().collect();
    if argv.get(1).is_some_and(|arg| arg == "underive") {
        argv.remove(1);
    }
    let args = Args::parse_from(argv);
    match run(&args) {
        Ok(found_unused) if found_unused && !args.fix => ExitCode::from(1),
        Ok(_) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            if check::interrupted() {
                ExitCode::from(130)
            } else {
                ExitCode::from(2)
            }
        }
    }
}

/// Returns whether unused derives were found.
fn run(args: &Args) -> Result<bool, String> {
    let note = |text: String| {
        if !args.quiet {
            eprintln!("{text}");
        }
    };
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let start = match &args.manifest_path {
        Some(manifest) => manifest
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf(),
        None => here.clone(),
    };
    let location = Location::find(&start).map_err(|e| e.to_string())?;
    // First of all, since the source files are read next (ADR-0013).
    let (mut files, left_behind) = Files::open(&location.journal_dir).map_err(|e| e.to_string())?;
    if !left_behind.put_back.is_empty() {
        eprintln!("warning: an earlier run was killed and had left source files edited; put back:");
        for path in &left_behind.put_back {
            let path = path.strip_prefix(&location.root).unwrap_or(path);
            eprintln!("    {}", path.display());
        }
    }
    if let Some(problem) = left_behind.problem() {
        return Err(format!("an earlier run was killed: {problem}"));
    }
    let outside = location.outside.clone();
    let workspace = Workspace::read(location).map_err(|e| e.to_string())?;
    for (path, why) in &workspace.skipped {
        eprintln!("warning: skipped {}: {why}", path.display());
    }
    for (place, why) in &workspace.stray {
        eprintln!("warning: {place}: {why}");
    }
    // The command line takes the place of `Cargo.toml` as a whole (ADR-0009).
    let selection = if args.all_traits {
        Selection::all()
    } else if !args.skip.is_empty() || !args.only.is_empty() {
        Selection::new(&args.skip, &args.only)?
    } else if let Some((table, settings)) = &workspace.settings {
        Selection::new(&settings.skip, &settings.only)
            .map_err(|why| format!("[{table}] in Cargo.toml: {why}"))?
    } else {
        Selection::all()
    };
    if let Some(asked) = selection.asked() {
        let from_file = args.skip.is_empty() && args.only.is_empty();
        match &workspace.settings {
            Some((table, _)) if from_file => note(format!("{asked}, as [{table}] says")),
            _ => note(asked.to_owned()),
        }
    }
    let packages = workspace.checked_packages(&args.package)?;
    if !args.package.is_empty() {
        let names: Vec<&str> = packages.iter().copied().collect();
        note(format!(
            "checking only the derives of {}; the whole workspace is compiled",
            names.join(", ")
        ));
    }
    if !args.allow_dirty {
        require_clean_tree(&workspace.root, &outside)?;
    }
    // After this, Ctrl-C and the signals that ask the process to end (SIGTERM, SIGHUP) no
    // longer end it on the spot: the search stops, and the files are put back first.
    ctrlc::set_handler(check::interrupt).map_err(|e| e.to_string())?;

    let clippy = args.clippy || workspace.settings.as_ref().is_some_and(|(_, s)| s.clippy);
    if clippy && !check::clippy_is_installed() {
        return Err(
            "clippy is not installed for this toolchain; add it with `rustup component add \
             clippy`"
                .to_owned(),
        );
    }
    // The first compile of a workspace can take minutes, with nothing else to show.
    check::show_progress(!args.quiet);
    note(if clippy {
        "checking the workspace as it is, with clippy".to_owned()
    } else {
        "checking the workspace as it is".to_owned()
    });
    let check = Check {
        lint_cap: std::env::current_exe().ok(),
        clippy,
        ..Check::new(&workspace.root)
    };
    // The command line adds to what `Cargo.toml` asks for: one more compile can only keep
    // a derive (ADR-0011).
    let mut request = configure::Request {
        features: args.features.clone(),
        no_default_features: args.no_default_features,
        targets: args.target.clone(),
    };
    if let Some((_, settings)) = &workspace.settings {
        let listed = settings.features.iter().map(|features| features.join(","));
        request.features.splice(0..0, listed);
        request.no_default_features |= settings.no_default_features;
        request
            .targets
            .splice(0..0, settings.targets.iter().cloned());
    }
    let baseline = configure::baseline(&workspace, &check, &request).map_err(|e| {
        if check::interrupted() {
            "interrupted; the source files were not changed".to_owned()
        } else {
            let cargo = if clippy { "clippy" } else { "check" };
            format!("{e}. Run `cargo {cargo} --workspace --all-targets` to see the errors.")
        }
    })?;
    for why in &baseline.left_out {
        eprintln!("warning: {why}");
    }
    let mut skipped: Vec<String> = match &workspace.settings {
        Some((_, settings)) => settings.skip_targets.clone(),
        None => Vec::new(),
    };
    skipped.extend(args.skip_target.iter().cloned());
    let left_out = platform::left_out(
        &workspace,
        &baseline.checks,
        &baseline.seen.compiled,
        &skipped,
    )?;
    if !left_out.sites.is_empty() {
        eprintln!(
            "warning: {}",
            platform::warning(&left_out.sites, &workspace.root)
        );
    }
    match left_out.on_purpose {
        0 => {}
        1 => note("1 place is compiled only for a target that is skipped".to_owned()),
        n => note(format!(
            "{n} places are compiled only for a target that is skipped"
        )),
    }
    let configurations: Vec<String> = baseline.checks.iter().map(Check::name).collect();
    if configurations.len() > 1 {
        note(format!(
            "compiling with {}",
            configurations.join(", and with ")
        ));
    }
    let mut candidates = workspace.candidates(&baseline.seen);
    let is_checked =
        |c: &Candidate| selection.includes(c.tr) && packages.contains(workspace.package_of(c));
    candidates.retain(is_checked);
    let mut left_alone = workspace.left_alone(&baseline.seen);
    left_alone.retain(|(c, _)| is_checked(c));
    let public = left_alone.iter();
    let public = public.filter(|(_, why)| *why == LeftAlone::Public).count();
    for why in [
        LeftAlone::Public,
        LeftAlone::Deref,
        LeftAlone::SerdeAttributes,
    ] {
        let derives = left_alone.iter().filter(|(_, reason)| *reason == why);
        let types: Vec<&str> = derives.map(|(c, _)| c.type_name.as_str()).collect();
        if let Some(text) = report::left_alone(&types, &why) {
            note(text);
        }
    }
    let used_outside = workspace.used_outside.iter();
    for used in used_outside.filter(|used| packages.contains(used.member.as_str())) {
        let by = used.by.strip_prefix(&workspace.root).unwrap_or(&used.by);
        note(format!(
            "the public types of {} are left alone: {}, which is not in the workspace, uses it",
            used.member,
            by.display()
        ));
    }
    // A doc test can use a derive on a public type of a library, and `cargo check` does
    // not compile doc tests (ADR-0007).
    let mut doc_tests = None;
    if candidates.iter().any(|c| c.in_reach_of_doc_tests) {
        note("compiling the doc tests as they are".to_owned());
        match configure::doc_tests(&baseline.checks) {
            Ok(compiled) => doc_tests = Some(compiled),
            Err(_) if check::interrupted() => {
                return Err("interrupted; the source files were not changed".to_owned());
            }
            Err(why) => {
                eprintln!(
                    "warning: the doc tests do not compile as they are ({}), so the derives \
                     on the public types of libraries are left alone",
                    why.trim_end()
                );
                candidates.retain(|c| !c.in_reach_of_doc_tests);
            }
        }
    }
    check::show_progress(false);
    let empty = report::Result {
        workspace_root: &workspace.root,
        configurations: &configurations,
        packages: packages.iter().copied().collect(),
        traits: selection.names(),
        clippy,
        candidates: candidates.len(),
        rounds: 0,
        fixed: args.fix,
        imports_removed: 0,
        unused: Vec::new(),
        kept_for_warnings: Vec::new(),
        left_out_for_platform: left_out.sites,
        public_left_alone: public,
    };
    if candidates.is_empty() {
        if args.json {
            println!("{}", report::json(&empty));
        } else {
            println!("there are no derives to check");
        }
        return Ok(false);
    }
    let with_candidates: BTreeSet<&PathBuf> = candidates.iter().map(|c| &c.file).collect();
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    note(format!(
        "{} candidate derive{} in {} file{}",
        candidates.len(),
        plural(candidates.len()),
        with_candidates.len(),
        plural(with_candidates.len())
    ));

    let kept = workspace.kept_by_comment(&packages);
    if kept > 0 {
        let derives = if kept == 1 {
            "derive has"
        } else {
            "derives have"
        };
        note(format!("{kept} {derives} a keep comment"));
    }

    // Paths are shown from the current directory when the workspace is under it.
    let base = workspace::resolved(&here).unwrap_or(here);
    let base = if workspace.root.starts_with(&base) {
        base
    } else {
        workspace.root.clone()
    };
    let base_prefix = format!("{}{}", base.display(), std::path::MAIN_SEPARATOR);
    let mut tree = Tree::new(&workspace, baseline.checks.clone(), &mut files);
    if let Some(doc_tests) = doc_tests {
        tree = tree.with_doc_tests(doc_tests, &candidates);
    }
    let found = {
        let mut guarded = Guarded { tree: &mut tree };
        let mut on_round = |round: &Round| {
            note(describe(round));
            if args.verbose {
                for error in &round.unread {
                    eprintln!("    not read: {}", error.replace(&base_prefix, ""));
                }
            }
        };
        solve::search(
            &candidates,
            &workspace.defaults,
            &mut guarded,
            &mut on_round,
        )
    };
    let found = match found {
        Ok(found) => found,
        Err(e) => {
            // The files go back before the error is shown.
            return Err(match tree.restore().problem() {
                None => format!("{e}; the edits of the search are undone"),
                Some(problem) => format!("{e}; {problem}"),
            });
        }
    };

    let unused: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| found.unused.contains(&c.id))
        .collect();
    let kept_for_warnings: Vec<(&Candidate, &str)> = candidates
        .iter()
        .filter_map(|c| Some((c, found.kept_for_warnings.get(&c.id)?.as_str())))
        .collect();
    let mut imports_removed = 0;
    if args.fix {
        if let Err(e) = tree.write(&found.unused) {
            let problem = tree.restore().problem();
            let problem = problem.unwrap_or("the edits of the search are undone".to_owned());
            return Err(format!("{e}; {problem}"));
        }
        if !unused.is_empty() {
            note("removing the imports that are left unused".to_owned());
            let edited: BTreeSet<usize> = found.unused.iter().map(|id| id.file).collect();
            let known = &baseline.known_imports;
            let cleaned = imports::clean(&baseline.checks, &workspace, &edited, known, &mut files);
            files.finish().map_err(|e| e.to_string())?;
            imports_removed = cleaned
                .map_err(|e| format!("the derives are removed, but not the unused imports: {e}"))?;
        }
    } else if let Some(problem) = tree.restore().problem() {
        return Err(problem);
    }

    if args.json {
        let result = report::Result {
            rounds: found.rounds,
            imports_removed,
            unused: unused.clone(),
            kept_for_warnings,
            ..empty
        };
        println!("{}", report::json(&result));
        return Ok(!unused.is_empty());
    }
    print!("{}", report::list(&unused, &base));
    if !unused.is_empty() {
        println!();
    }
    println!(
        "{}",
        report::summary(unused.len(), candidates.len(), args.fix)
    );
    if imports_removed > 0 {
        let imports = if imports_removed == 1 {
            "import that was"
        } else {
            "imports that were"
        };
        println!("removed {imports_removed} {imports} left unused");
    }
    if !unused.is_empty() && !args.fix && !args.quiet {
        eprintln!("run `cargo underive --fix` to remove them");
    }
    let kept = report::kept(&kept_for_warnings, &base, clippy);
    if !kept.is_empty() {
        println!();
        print!("{kept}");
    }
    Ok(!unused.is_empty())
}

/// The other way this binary runs (ADR-0005): cargo starts it in place of the compiler for
/// the crates of the workspace, as `cargo-underive <rustc> <arguments>`. It runs the
/// compiler with the lints capped at warnings, so that `#![deny(warnings)]` or
/// `-D warnings` does not turn the import a removed derive leaves unused into an error.
fn compile_with_capped_lints() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(rustc) = args.next() else {
        eprintln!(
            "error: {} is set, but no compiler was given",
            check::WRAPPER_ENV
        );
        return ExitCode::from(2);
    };
    let args: Vec<_> = args.collect();
    let mut command = Command::new(rustc);
    command.args(&args);
    if !args
        .iter()
        .any(|arg| arg.to_string_lossy().starts_with("--cap-lints"))
    {
        command.args(["--cap-lints", "warn"]);
    }
    match command.status() {
        Ok(status) => ExitCode::from(status.code().map_or(1, |code| code as u8)),
        Err(e) => {
            eprintln!("error: could not run the compiler: {e}");
            ExitCode::from(2)
        }
    }
}

/// The rule of `cargo fix` (ADR-0004): with a clean tree, `git checkout` undoes anything
/// that goes wrong.
///
/// `outside` has the members that are not under the root. They can be in another
/// repository, so git is asked about each.
fn require_clean_tree(root: &Path, outside: &[PathBuf]) -> Result<(), String> {
    for dir in std::iter::once(root).chain(outside.iter().map(PathBuf::as_path)) {
        let status = Command::new("git")
            .current_dir(dir)
            .args(["status", "--porcelain", "--", "."])
            .stdin(Stdio::null())
            .output();
        let changed = match status {
            Ok(output) if output.status.success() => {
                String::from_utf8_lossy(&output.stdout).lines().count()
            }
            _ => {
                return Err(format!(
                    "{} is not in a git repository, so edits could not be undone with git; \
                     pass --allow-dirty to run anyway",
                    dir.display()
                ));
            }
        };
        if changed > 0 {
            let place = if dir == root {
                String::new()
            } else {
                format!(" in {}", dir.display())
            };
            return Err(format!(
                "the working tree has {changed} uncommitted changes{place}, and the search edits \
                 source files while it runs; commit or stash them, or pass --allow-dirty"
            ));
        }
    }
    Ok(())
}

/// Stops the search at the next compile once the process was asked to stop.
struct Guarded<'a, 'w> {
    tree: &'a mut Tree<'w>,
}

impl Build for Guarded<'_, '_> {
    fn build(&mut self, removed: &BTreeSet<DeriveId>) -> Result<Outcome, BuildError> {
        if check::interrupted() {
            return Err(BuildError::Interrupted);
        }
        let outcome = self.tree.build(removed);
        // cargo was stopped as well, so what it returned is not an answer.
        if check::interrupted() {
            return Err(BuildError::Interrupted);
        }
        outcome
    }
}

fn describe(round: &Round) -> String {
    let Round {
        number,
        removed,
        errors,
        restored,
        ..
    } = round;
    let count = |n: &usize, what: &str| format!("{n} {what}{}", if *n == 1 { "" } else { "s" });
    let errors = match round.errors_from {
        Source::Compiler => count(errors, "error"),
        Source::NewWarnings => count(errors, "new warning"),
        Source::DocTests => format!("{} in the doc tests", count(errors, "error")),
    };
    let names = if round.errors == 1 { "names" } else { "name" };
    let restored = count(restored, "derive");
    let what = match round.step {
        Step::Compiled => "compiles".to_owned(),
        Step::Restored => format!("{errors}, {restored} put back"),
        Step::RestoredLoosely => format!("{errors}, {restored} put back on a guess"),
        Step::RestoredByName => {
            format!("{errors}, {restored} put back for types that share a name")
        }
        Step::SplitByName => {
            format!("{errors} about types that share a name, trying those apart")
        }
        Step::Split => format!("{errors} that {names} no derive, trying half"),
        Step::Isolated => format!("{errors} that {names} no derive, 1 derive put back"),
    };
    format!(
        "round {number}: {} removed, {what}",
        count(removed, "derive")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_are_well_formed() {
        use clap::CommandFactory;
        Args::command().debug_assert();
    }

    #[test]
    fn a_round_is_described() {
        let round = Round {
            number: 3,
            removed: 40,
            errors: 2,
            step: Step::Restored,
            restored: 5,
            unread: Vec::new(),
            errors_from: Source::Compiler,
        };
        assert_eq!(
            describe(&round),
            "round 3: 40 derives removed, 2 errors, 5 derives put back"
        );
        let round = Round {
            number: 4,
            removed: 35,
            errors: 0,
            step: Step::Compiled,
            restored: 0,
            unread: Vec::new(),
            errors_from: Source::Compiler,
        };
        assert_eq!(describe(&round), "round 4: 35 derives removed, compiles");
        let round = Round {
            number: 5,
            removed: 1,
            errors: 1,
            step: Step::Restored,
            restored: 1,
            unread: Vec::new(),
            errors_from: Source::DocTests,
        };
        assert_eq!(
            describe(&round),
            "round 5: 1 derive removed, 1 error in the doc tests, 1 derive put back"
        );
    }
}
