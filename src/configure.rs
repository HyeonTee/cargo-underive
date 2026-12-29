//! Chooses the check configurations and compiles the unchanged workspace in each.
//!
//! A derive is unused only if the workspace compiles without it in every check
//! configuration. A use that sits under `#[cfg(feature = "x")]` is only seen by a compile
//! that has the feature on, so a workspace with features is also compiled with all of them.

use std::collections::BTreeSet;

use crate::check::{Check, Features};
use crate::imports::{self, Key};
use crate::workspace::{DocBaseline, Seen, Workspace};

/// The check configurations the user asked for on top of the automatic ones.
#[derive(Default)]
pub struct Request {
    /// One more configuration for each list: `--features a,b`.
    pub features: Vec<String>,
    /// One more configuration without the default features.
    pub no_default_features: bool,
    /// For each target triple, the configurations of the default features and of all
    /// features once more, compiled for that platform.
    pub targets: Vec<String>,
}

/// The result of compiling the unchanged workspace.
#[derive(Debug)]
pub struct Baseline {
    /// The configurations the search compiles in, the default features first.
    pub checks: Vec<Check>,
    pub seen: Seen,
    /// The unused-import warnings that were there before anything was edited.
    pub known_imports: BTreeSet<Key>,
    /// Configurations that were left out, each with the reason, for the user to read.
    pub left_out: Vec<String>,
}

/// Compiles the unchanged workspace in each configuration.
///
/// The default features and whatever the user asked for must compile. The compile with
/// all features is added without being asked for, so it is only left out when it fails:
/// features can exclude each other.
pub fn baseline(
    workspace: &Workspace,
    base: &Check,
    request: &Request,
) -> Result<Baseline, String> {
    // Each with whether it must compile.
    let mut wanted: Vec<(Option<String>, Features, bool)> = vec![(None, Features::Default, true)];
    if workspace.has_features {
        wanted.push((None, Features::All, false));
    }
    if request.no_default_features {
        wanted.push((None, Features::NoDefault, true));
    }
    for list in &request.features {
        wanted.push((None, Features::List(list.clone()), true));
    }
    for target in &request.targets {
        wanted.push((Some(target.clone()), Features::Default, true));
        if workspace.has_features {
            wanted.push((Some(target.clone()), Features::All, false));
        }
    }
    let mut once = Vec::new();
    wanted.retain(|(target, features, _)| {
        let new = !once.contains(&(target.clone(), features.clone()));
        once.push((target.clone(), features.clone()));
        new
    });

    let mut baseline = Baseline {
        checks: Vec::new(),
        seen: Seen::default(),
        known_imports: BTreeSet::new(),
        left_out: Vec::new(),
    };
    for (target, features, required) in wanted {
        let mut check = Check {
            features,
            target,
            ..base.clone()
        };
        let name = check.name();
        let failure = match check.run() {
            Ok(outcome) if outcome.success => {
                check.sources = Some(outcome.compiled.clone());
                check.known_warnings = Some(crate::check::count_warnings(&outcome.warnings));
                baseline.seen.compiled.extend(outcome.compiled);
                baseline.seen.in_libraries.extend(outcome.in_libraries);
                baseline.seen.all_features |= check.features == Features::All;
                baseline
                    .known_imports
                    .extend(imports::keys(&outcome.unused_imports));
                baseline.checks.push(check);
                continue;
            }
            Ok(outcome) => {
                let first = outcome.errors.first().map_or("", |e| e.message.as_str());
                format!("{} errors, the first: {first}", outcome.errors.len())
            }
            Err(e) => e.to_string(),
        };
        if required {
            // What a compile for a platform without its standard library says.
            let hint = match &check.target {
                Some(target) if failure.contains("can't find crate for") => {
                    format!("; if the target is not installed: `rustup target add {target}`")
                }
                _ => String::new(),
            };
            return Err(format!(
                "the workspace does not compile as it is with {name} ({failure}){hint}"
            ));
        }
        baseline.left_out.push(format!(
            "the workspace does not compile with {name}, so uses that need a feature which is off by default are not seen"
        ));
    }
    Ok(baseline)
}

/// Compiles the doc tests of the unchanged workspace (ADR-0007), in each of the `checks`
/// that is for the platform cargo runs on. For another platform cargo does not compile
/// them.
///
/// The search compiles the doc tests again whenever it removes a derive they can use, and
/// what they give then only means something next to what they gave here. So they must
/// compile as they are.
pub fn doc_tests(checks: &[Check]) -> Result<DocBaseline, String> {
    let host = crate::check::host();
    let mut compiled = Vec::new();
    for check in checks.iter().filter(|check| check.target.is_none()) {
        let name = check.name();
        match check.doc_tests(host.as_deref()) {
            Ok(doc_tests) if doc_tests.errors.is_empty() => {
                compiled.push((check.clone(), doc_tests.results));
            }
            Ok(doc_tests) => {
                let first = doc_tests.errors.first().map_or("", |e| e.message.as_str());
                return Err(format!(
                    "with {name}: {} errors, the first: {first}",
                    doc_tests.errors.len()
                ));
            }
            Err(e) => return Err(format!("with {name}: {e}")),
        }
    }
    Ok(DocBaseline {
        checks: compiled,
        host,
        ended: std::time::Instant::now(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    fn names(baseline: &Baseline) -> Vec<String> {
        baseline.checks.iter().map(Check::name).collect()
    }

    #[test]
    fn a_workspace_without_features_has_one_configuration() {
        let copy = testutil::copy_of("basic", "configure-plain");
        let workspace = Workspace::load(&copy).unwrap();
        let baseline = baseline(
            &workspace,
            &Check::new(&workspace.root),
            &Request::default(),
        )
        .unwrap();
        assert_eq!(names(&baseline), ["default features"]);
        assert!(!baseline.seen.all_features);
        assert!(
            baseline
                .seen
                .compiled
                .contains(&workspace.root.join("src/lib.rs"))
        );
        assert!(baseline.left_out.is_empty());
    }

    #[test]
    fn a_workspace_with_features_is_also_compiled_with_all_of_them() {
        let copy = testutil::copy_of("features", "configure-features");
        let workspace = Workspace::load(&copy).unwrap();
        let baseline = baseline(
            &workspace,
            &Check::new(&workspace.root),
            &Request::default(),
        )
        .unwrap();
        assert_eq!(names(&baseline), ["default features", "all features"]);
        assert!(baseline.seen.all_features);
        // Only the compile with all features has this file in it.
        assert!(
            baseline
                .seen
                .compiled
                .contains(&workspace.root.join("src/gated.rs"))
        );
    }

    #[test]
    fn requested_configurations_are_added_once() {
        let copy = testutil::copy_of("features", "configure-requested");
        let workspace = Workspace::load(&copy).unwrap();
        let request = Request {
            features: vec!["extra".to_owned(), "extra".to_owned()],
            no_default_features: true,
            targets: Vec::new(),
        };
        let baseline = baseline(&workspace, &Check::new(&workspace.root), &request).unwrap();
        assert_eq!(
            names(&baseline),
            [
                "default features",
                "all features",
                "no default features",
                "features extra"
            ]
        );
    }

    #[test]
    fn a_target_adds_its_own_configurations() {
        let copy = testutil::copy_of("features", "configure-target");
        let workspace = Workspace::load(&copy).unwrap();
        // The platform the tests run on is the one target that is sure to be installed.
        let host = host();
        let request = Request {
            targets: vec![host.clone(), host.clone()],
            ..Request::default()
        };
        let baseline = baseline(&workspace, &Check::new(&workspace.root), &request).unwrap();
        assert_eq!(
            names(&baseline),
            [
                "default features".to_owned(),
                "all features".to_owned(),
                format!("default features for {host}"),
                format!("all features for {host}"),
            ]
        );
    }

    #[test]
    fn a_target_that_is_not_installed_is_an_error_that_says_so() {
        let copy = testutil::copy_of("basic", "configure-no-target");
        let workspace = Workspace::load(&copy).unwrap();
        let request = Request {
            targets: vec!["no-such-target".to_owned()],
            ..Request::default()
        };
        let error = baseline(&workspace, &Check::new(&workspace.root), &request).unwrap_err();
        assert!(
            error.contains("default features for no-such-target"),
            "{error}"
        );
    }

    fn host() -> String {
        let output = std::process::Command::new("rustc")
            .arg("-vV")
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .unwrap()
            .to_owned()
    }

    #[test]
    fn all_features_is_left_out_when_it_does_not_compile() {
        let copy = testutil::copy_of("features", "configure-exclusive");
        let lib = copy.join("src/lib.rs");
        let source = std::fs::read_to_string(&lib).unwrap();
        std::fs::write(
            &lib,
            format!("{source}\n#[cfg(feature = \"extra\")]\ncompile_error!(\"not with extra\");\n"),
        )
        .unwrap();
        let workspace = Workspace::load(&copy).unwrap();
        let base = Check::new(&workspace.root);
        let baseline = self::baseline(&workspace, &base, &Request::default()).unwrap();
        assert_eq!(names(&baseline), ["default features"]);
        assert!(!baseline.seen.all_features);
        assert_eq!(baseline.left_out.len(), 1);
        assert!(baseline.left_out[0].contains("all features"));

        // Asked for, the same failure is an error.
        let request = Request {
            features: vec!["extra".to_owned()],
            no_default_features: false,
            targets: Vec::new(),
        };
        let error = self::baseline(&workspace, &base, &request).unwrap_err();
        assert!(error.contains("features extra"), "{error}");
        assert!(error.contains("not with extra"), "{error}");
    }

    #[test]
    fn a_workspace_that_does_not_compile_is_an_error() {
        let copy = testutil::copy_of("basic", "configure-broken");
        let lib = copy.join("src/lib.rs");
        let source = std::fs::read_to_string(&lib).unwrap();
        std::fs::write(
            &lib,
            format!("{source}\nfn broken() -> u8 {{ \"text\" }}\n"),
        )
        .unwrap();
        let workspace = Workspace::load(&copy).unwrap();
        let error = baseline(
            &workspace,
            &Check::new(&workspace.root),
            &Request::default(),
        )
        .unwrap_err();
        assert!(
            error.contains("does not compile as it is with default features"),
            "{error}"
        );
        assert!(error.contains("mismatched types"), "{error}");
    }
}
