//! Chooses the check configurations and compiles the unchanged workspace in each.
//!
//! A derive is unused only if the workspace compiles without it in every check
//! configuration. A use that sits under `#[cfg(feature = "x")]` is only seen by a compile
//! that has the feature on, so a workspace with features is also compiled with all of them.

use std::collections::BTreeSet;

use crate::check::{Check, Features};
use crate::imports::{self, Key};
use crate::workspace::{Seen, Workspace};

/// The check configurations the user asked for on top of the automatic ones.
#[derive(Default)]
pub struct Request {
    /// One more configuration for each list: `--features a,b`.
    pub features: Vec<String>,
    /// One more configuration without the default features.
    pub no_default_features: bool,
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
    let mut wanted: Vec<(Features, bool)> = vec![(Features::Default, true)];
    if workspace.has_features {
        wanted.push((Features::All, false));
    }
    if request.no_default_features {
        wanted.push((Features::NoDefault, true));
    }
    for list in &request.features {
        let features = Features::List(list.clone());
        if !wanted.iter().any(|(known, _)| *known == features) {
            wanted.push((features, true));
        }
    }

    let mut baseline = Baseline {
        checks: Vec::new(),
        seen: Seen::default(),
        known_imports: BTreeSet::new(),
        left_out: Vec::new(),
    };
    for (features, required) in wanted {
        let mut check = Check {
            features,
            ..base.clone()
        };
        let name = check.features.name();
        let failure = match check.run() {
            Ok(outcome) if outcome.success => {
                check.sources = Some(outcome.compiled.clone());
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
            return Err(format!(
                "the workspace does not compile as it is with {name} ({failure})"
            ));
        }
        baseline.left_out.push(format!(
            "the workspace does not compile with {name}, so uses that need a feature which is off by default are not seen"
        ));
    }
    Ok(baseline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    fn names(baseline: &Baseline) -> Vec<String> {
        baseline.checks.iter().map(|c| c.features.name()).collect()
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
