//! Which traits a run checks (ADR-0009), and what `Cargo.toml` says about a run.

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::scan::Trait;

/// The `underive` table of the metadata in `Cargo.toml`:
///
/// ```toml
/// [workspace.metadata.underive]
/// skip = ["Debug", "Eq", "Copy"]
/// clippy = true
/// targets = ["x86_64-pc-windows-msvc"]
/// features = [["tls", "json"]]
/// no-default-features = true
/// skip-targets = ["x86_64-unknown-freebsd"]
/// ```
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Settings {
    #[serde(default)]
    pub skip: Vec<String>,
    #[serde(default)]
    pub only: Vec<String>,
    /// Compile with clippy (ADR-0010).
    #[serde(default)]
    pub clippy: bool,
    /// One more check configuration for each list of features, as `--features` adds
    /// (ADR-0011).
    #[serde(default)]
    pub features: Vec<Vec<String>>,
    /// One more check configuration without the default features.
    #[serde(default)]
    pub no_default_features: bool,
    /// The platforms to compile for as well, as `--target` adds.
    #[serde(default)]
    pub targets: Vec<String>,
    /// The platforms whose code is left out on purpose, as `--skip-target` adds
    /// (ADR-0012).
    #[serde(default)]
    pub skip_targets: Vec<String>,
}

/// The traits whose derives are candidates.
#[derive(Debug, PartialEq)]
pub struct Selection {
    traits: BTreeSet<Trait>,
    /// How the selection was asked for, to say it back: `not checking Debug and Eq`.
    asked: Option<String>,
}

impl Selection {
    /// Every handled trait.
    pub fn all() -> Selection {
        Selection {
            traits: Trait::ALL.into_iter().collect(),
            asked: None,
        }
    }

    /// Every handled trait but the ones in `skip`, or only the ones in `only`. A name can
    /// hold several, separated by commas.
    pub fn new(skip: &[String], only: &[String]) -> Result<Selection, String> {
        let skip = traits(skip)?;
        let only = traits(only)?;
        match (skip.is_empty(), only.is_empty()) {
            (true, true) => Ok(Selection::all()),
            (false, false) => Err("`skip` and `only` cannot both be given".to_owned()),
            (false, true) => Ok(Selection {
                traits: Trait::ALL
                    .into_iter()
                    .filter(|tr| !skip.contains(tr))
                    .collect(),
                asked: Some(format!("not checking {}", list(&skip))),
            }),
            (true, false) => Ok(Selection {
                asked: Some(format!("checking only {}", list(&only))),
                traits: only,
            }),
        }
    }

    pub fn includes(&self, tr: Trait) -> bool {
        self.traits.contains(&tr)
    }

    /// The names of the traits that are checked, in the order of [`Trait::ALL`].
    pub fn names(&self) -> Vec<&'static str> {
        self.traits.iter().map(|tr| tr.name()).collect()
    }

    /// What was asked for, when it is not every trait.
    pub fn asked(&self) -> Option<&str> {
        self.asked.as_deref()
    }
}

fn traits(names: &[String]) -> Result<BTreeSet<Trait>, String> {
    let mut traits = BTreeSet::new();
    for name in names.iter().flat_map(|names| names.split(',')) {
        let name = name.trim();
        match Trait::from_name(name) {
            Some(tr) => traits.insert(tr),
            None if name.is_empty() => continue,
            None => {
                let handled: Vec<&str> = Trait::ALL.iter().map(|tr| tr.name()).collect();
                return Err(format!(
                    "`{name}` is not a trait that is checked; those are {}",
                    handled.join(", ")
                ));
            }
        };
    }
    Ok(traits)
}

/// `Debug`, `Debug and Eq`, `Debug, Eq and Copy`.
fn list(traits: &BTreeSet<Trait>) -> String {
    let names: Vec<&str> = traits.iter().map(|tr| tr.name()).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn nothing_asked_for_is_every_trait() {
        let all = Selection::new(&[], &[]).unwrap();
        assert_eq!(all, Selection::all());
        assert_eq!(all.names().len(), 11);
        assert_eq!(all.asked(), None);
    }

    #[test]
    fn skipped_traits_are_left_out() {
        let selection = Selection::new(&names(&["Eq,Debug", " Copy "]), &[]).unwrap();
        assert!(!selection.includes(Trait::Debug) && !selection.includes(Trait::Copy));
        assert!(selection.includes(Trait::Clone) && selection.includes(Trait::Serialize));
        assert_eq!(selection.names().len(), 8);
        assert_eq!(selection.asked(), Some("not checking Debug, Copy and Eq"));
    }

    #[test]
    fn only_the_named_traits_are_checked() {
        let selection = Selection::new(&[], &names(&["Serialize", "Deserialize"])).unwrap();
        assert_eq!(selection.names(), ["Serialize", "Deserialize"]);
        assert_eq!(
            selection.asked(),
            Some("checking only Serialize and Deserialize")
        );
        let one = Selection::new(&[], &names(&["Hash"])).unwrap();
        assert_eq!(one.asked(), Some("checking only Hash"));
    }

    #[test]
    fn a_name_that_is_not_handled_is_an_error() {
        let error = Selection::new(&names(&["Debgu"]), &[]).unwrap_err();
        assert!(
            error.starts_with("`Debgu` is not a trait that is checked"),
            "{error}"
        );
        assert!(error.ends_with("Serialize, Deserialize"), "{error}");
        // A path is not a name: the derive is found by its last segment as it is.
        assert!(Selection::new(&[], &names(&["serde::Serialize"])).is_err());
    }

    #[test]
    fn skip_and_only_together_are_an_error() {
        let error = Selection::new(&names(&["Debug"]), &names(&["Clone"])).unwrap_err();
        assert_eq!(error, "`skip` and `only` cannot both be given");
    }

    #[test]
    fn the_table_is_read_and_an_unknown_key_is_refused() {
        let settings: Settings =
            serde_json::from_value(serde_json::json!({"skip": ["Debug", "Eq"]})).unwrap();
        assert_eq!(settings.skip, ["Debug", "Eq"]);
        assert!(settings.only.is_empty() && !settings.clippy);
        let clippy: Settings = serde_json::from_value(serde_json::json!({"clippy": true})).unwrap();
        assert!(clippy.clippy && clippy.skip.is_empty());
        let configurations: Settings = serde_json::from_value(serde_json::json!({
            "features": [["tls", "json"], ["std"]],
            "no-default-features": true,
            "targets": ["x86_64-pc-windows-msvc"],
        }))
        .unwrap();
        assert_eq!(configurations.features, [vec!["tls", "json"], vec!["std"]]);
        assert!(configurations.no_default_features);
        assert_eq!(configurations.targets, ["x86_64-pc-windows-msvc"]);
        // One list of features is one compile, so a list of names alone is refused.
        let flat = serde_json::from_value::<Settings>(serde_json::json!({"features": ["tls"]}));
        assert!(flat.is_err());
        let unknown = serde_json::from_value::<Settings>(serde_json::json!({"skp": ["Debug"]}));
        assert!(
            unknown
                .unwrap_err()
                .to_string()
                .contains("unknown field `skp`")
        );
    }
}
