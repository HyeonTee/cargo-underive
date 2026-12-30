//! The text that is printed for the unused derives.

use std::path::Path;

use crate::platform::{self, Site};
use crate::workspace::{Candidate, LeftAlone};

/// One line per derive attribute that has an unused derive, in the order given:
///
/// ```text
/// src/model.rs:12  Order   Hash, PartialOrd
/// src/model.rs:40  Status  Serialize
/// ```
///
/// Paths are shown relative to `base` where they are under it.
pub fn list(unused: &[&Candidate], base: &Path) -> String {
    let mut rows: Vec<(String, &str, Vec<&str>)> = Vec::new();
    for candidate in unused {
        let path = candidate.file.strip_prefix(base).unwrap_or(&candidate.file);
        let place = format!("{}:{}", path.display(), candidate.line);
        match rows.last_mut() {
            Some((last_place, name, traits))
                if *last_place == place && *name == candidate.type_name =>
            {
                traits.push(candidate.tr.name());
            }
            _ => rows.push((place, &candidate.type_name, vec![candidate.tr.name()])),
        }
    }
    let place_width = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
    let name_width = rows.iter().map(|r| r.1.chars().count()).max().unwrap_or(0);
    let mut out = String::new();
    for (place, name, traits) in rows {
        let traits = traits.join(", ");
        out.push_str(&format!(
            "{place:<place_width$}  {name:<name_width$}  {traits}\n"
        ));
    }
    out
}

/// The derives that stay because the compiler warns without them (ADR-0008), under a line
/// that says so. Each row ends with the warning:
///
/// ```text
/// 1 derive is kept because the compiler warns without it:
/// src/table.rs:5  Table  PartialEq  field `loaded` is never read
/// ```
///
/// Nothing when there are none. With clippy, the line says "the compiler or clippy warns".
pub fn kept(kept: &[(&Candidate, &str)], base: &Path, clippy: bool) -> String {
    if kept.is_empty() {
        return String::new();
    }
    // The derives of one attribute that share a warning are one row.
    let mut rows: Vec<(String, &str, Vec<&str>, &str)> = Vec::new();
    for &(candidate, warning) in kept {
        let path = candidate.file.strip_prefix(base).unwrap_or(&candidate.file);
        let place = format!("{}:{}", path.display(), candidate.line);
        match rows
            .iter_mut()
            .find(|row| row.0 == place && row.1 == candidate.type_name && row.3 == warning)
        {
            Some(row) => row.2.push(candidate.tr.name()),
            None => rows.push((
                place,
                &candidate.type_name,
                vec![candidate.tr.name()],
                warning,
            )),
        }
    }
    let rows: Vec<(String, &str, String, &str)> = rows
        .into_iter()
        .map(|(place, name, traits, warning)| (place, name, traits.join(", "), warning))
        .collect();
    let width = |column: fn(&(String, &str, String, &str)) -> usize| {
        rows.iter().map(column).max().unwrap_or(0)
    };
    let place_width = width(|row| row.0.chars().count());
    let name_width = width(|row| row.1.chars().count());
    let traits_width = width(|row| row.2.chars().count());
    let who = if clippy {
        "the compiler or clippy"
    } else {
        "the compiler"
    };
    let mut out = if kept.len() == 1 {
        format!("1 derive is kept because {who} warns without it:\n")
    } else {
        format!(
            "{} derives are kept because {who} warns without them:\n",
            kept.len()
        )
    };
    for (place, name, traits, warning) in rows {
        out.push_str(&format!(
            "{place:<place_width$}  {name:<name_width$}  {traits:<traits_width$}  {warning}\n"
        ));
    }
    out
}

/// The line about derives that a compile cannot judge (ADR-0003, ADR-0014). `types` has the name of
/// the type of each, in source order. Three names are shown at most.
pub fn left_alone(types: &[&str], why: &LeftAlone) -> Option<String> {
    let mut names: Vec<&str> = Vec::new();
    for name in types {
        if !names.contains(name) {
            names.push(name);
        }
    }
    let derives = match types.len() {
        0 => return None,
        1 => "1 derive is left alone".to_owned(),
        n => format!("{n} derives are left alone"),
    };
    let why = match why {
        // Most types of a library are public, so their names would say little.
        LeftAlone::Public => {
            return Some(format!(
                "{derives}, since a public type of a library may be used outside the workspace"
            ));
        }
        LeftAlone::Deref => {
            "without it, a call could go to the type that the type derefs to and still compile"
        }
        LeftAlone::SerdeAttributes => {
            "another macro on the type may read the `#[serde(...)]` attributes that go with it"
        }
    };
    let mut shown = names[..names.len().min(3)].join(", ");
    if names.len() > 3 {
        shown.push_str(&format!(" and {} more", names.len() - 3));
    }
    Some(format!("{derives}, since {why}: {shown}"))
}

/// The closing line: how many of the candidates are unused.
pub fn summary(unused: usize, candidates: usize, fixed: bool) -> String {
    let derives = if candidates == 1 { "derive" } else { "derives" };
    match (unused, fixed) {
        (0, _) if candidates == 1 => "the 1 derive that was checked is used".to_owned(),
        (0, _) => format!("all {candidates} derives that were checked are used"),
        (_, false) => format!("{unused} of {candidates} {derives} can be removed"),
        (_, true) => format!("removed {unused} of {candidates} {derives}"),
    }
}

/// Everything a run found, for the JSON output.
pub struct Result<'a> {
    pub workspace_root: &'a Path,
    /// The names of the check configurations that were compiled.
    pub configurations: &'a [String],
    /// The names of the packages whose derives were checked (ADR-0015).
    pub packages: Vec<&'a str>,
    /// The names of the traits whose derives were checked (ADR-0009).
    pub traits: Vec<&'static str>,
    /// The workspace was compiled with clippy (ADR-0010).
    pub clippy: bool,
    pub candidates: usize,
    pub rounds: usize,
    pub fixed: bool,
    pub imports_removed: usize,
    pub unused: Vec<&'a Candidate>,
    /// The derives that stay because the compiler warns without them, each with the
    /// warning (ADR-0008).
    pub kept_for_warnings: Vec<(&'a Candidate, &'a str)>,
    /// The places that are compiled for no platform that was checked (ADR-0012).
    pub left_out_for_platform: Vec<&'a Site>,
    /// How many derives were left alone for being on a public type of a library that other
    /// crates may use (ADR-0003).
    pub public_left_alone: usize,
}

/// The result as one JSON object. The files are relative to the workspace root, with `/`
/// on every platform.
pub fn json(result: &Result) -> String {
    let unused: Vec<serde_json::Value> = result
        .unused
        .iter()
        .map(|candidate| {
            let path = candidate
                .file
                .strip_prefix(result.workspace_root)
                .unwrap_or(&candidate.file);
            serde_json::json!({
                "file": path.to_string_lossy().replace('\\', "/"),
                "line": candidate.line,
                "type": candidate.type_name,
                "trait": candidate.tr.name(),
            })
        })
        .collect();
    let kept_for_warnings: Vec<serde_json::Value> = result
        .kept_for_warnings
        .iter()
        .map(|(candidate, warning)| {
            let path = candidate
                .file
                .strip_prefix(result.workspace_root)
                .unwrap_or(&candidate.file);
            serde_json::json!({
                "file": path.to_string_lossy().replace('\\', "/"),
                "line": candidate.line,
                "type": candidate.type_name,
                "trait": candidate.tr.name(),
                "warning": warning,
            })
        })
        .collect();
    let left_out_for_platform: Vec<serde_json::Value> = result
        .left_out_for_platform
        .iter()
        .map(|site| {
            let path = site
                .file
                .strip_prefix(result.workspace_root)
                .unwrap_or(&site.file);
            serde_json::json!({
                "file": path.to_string_lossy().replace('\\', "/"),
                "line": site.line,
                "condition": platform::on_one_line(&site.written),
            })
        })
        .collect();
    serde_json::json!({
        "workspace_root": result.workspace_root.to_string_lossy(),
        "configurations": result.configurations,
        "packages": result.packages,
        "traits": result.traits,
        "clippy": result.clippy,
        "candidates": result.candidates,
        "rounds": result.rounds,
        "fixed": result.fixed,
        "imports_removed": result.imports_removed,
        "unused": unused,
        "kept_for_warnings": kept_for_warnings,
        "left_out_for_platform": left_out_for_platform,
        "public_left_alone": result.public_left_alone,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::DeriveRef;
    use crate::scan::Trait;
    use crate::workspace::DeriveId;

    fn candidate(file: &str, line: usize, type_name: &str, tr: Trait) -> Candidate {
        Candidate {
            id: DeriveId {
                file: 0,
                at: DeriveRef {
                    ty: 0,
                    attr: 0,
                    tr: 0,
                },
            },
            type_name: type_name.to_owned(),
            tr,
            file: file.into(),
            line,
            in_reach_of_doc_tests: false,
        }
    }

    #[test]
    fn the_derives_of_one_attribute_share_a_line() {
        let all = [
            candidate("/w/src/model.rs", 12, "Order", Trait::Hash),
            candidate("/w/src/model.rs", 12, "Order", Trait::PartialOrd),
            candidate("/w/src/model.rs", 40, "Status", Trait::Serialize),
            candidate("/w/crates/a/src/lib.rs", 8, "주문", Trait::Clone),
            candidate("/elsewhere/x.rs", 1, "X", Trait::Debug),
        ];
        let unused: Vec<&Candidate> = all.iter().collect();
        assert_eq!(
            list(&unused, Path::new("/w")),
            "\
src/model.rs:12        Order   Hash, PartialOrd
src/model.rs:40        Status  Serialize
crates/a/src/lib.rs:8  주문      Clone
/elsewhere/x.rs:1      X       Debug
"
        );
    }

    #[test]
    fn two_attributes_of_one_type_have_a_line_each() {
        let all = [
            candidate("/w/a.rs", 1, "A", Trait::Clone),
            candidate("/w/a.rs", 3, "A", Trait::Debug),
        ];
        let unused: Vec<&Candidate> = all.iter().collect();
        assert_eq!(
            list(&unused, Path::new("/w")),
            "a.rs:1  A  Clone\na.rs:3  A  Debug\n"
        );
    }

    #[test]
    fn nothing_unused_is_an_empty_list() {
        assert_eq!(list(&[], Path::new("/w")), "");
    }

    #[test]
    fn the_json_names_every_unused_derive() {
        let all = [
            candidate("/w/src/model.rs", 12, "Order", Trait::Hash),
            candidate("/w/src/model.rs", 12, "Order", Trait::PartialOrd),
        ];
        let configurations = ["default features".to_owned(), "all features".to_owned()];
        let site = Site {
            file: "/w/src/sys.rs".into(),
            line: 4,
            written: "#[cfg(all(\n    windows,\n    feature = \"tls\",\n))]".to_owned(),
            predicate: platform::Predicate::Other,
        };
        let result = Result {
            workspace_root: Path::new("/w"),
            configurations: &configurations,
            packages: vec!["model"],
            traits: vec!["Hash", "PartialOrd"],
            clippy: false,
            candidates: 7,
            rounds: 3,
            fixed: false,
            imports_removed: 0,
            unused: all.iter().take(1).collect(),
            kept_for_warnings: vec![(&all[1], "field `id` is never read")],
            left_out_for_platform: vec![&site],
            public_left_alone: 3,
        };
        let value: serde_json::Value = serde_json::from_str(&json(&result)).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "workspace_root": "/w",
                "configurations": ["default features", "all features"],
                "packages": ["model"],
                "traits": ["Hash", "PartialOrd"],
                "clippy": false,
                "candidates": 7,
                "rounds": 3,
                "fixed": false,
                "imports_removed": 0,
                "unused": [
                    {"file": "src/model.rs", "line": 12, "type": "Order", "trait": "Hash"},
                ],
                "kept_for_warnings": [
                    {
                        "file": "src/model.rs", "line": 12, "type": "Order",
                        "trait": "PartialOrd", "warning": "field `id` is never read",
                    },
                ],
                "left_out_for_platform": [
                    {
                        "file": "src/sys.rs", "line": 4,
                        "condition": "#[cfg(all(windows, feature = \"tls\"))]",
                    },
                ],
                "public_left_alone": 3,
            })
        );
        assert!(!json(&result).contains('\n'));
    }

    #[test]
    fn the_kept_derives_are_listed_with_their_warning() {
        let all = [
            candidate("/w/src/model.rs", 12, "Order", Trait::PartialEq),
            candidate("/w/src/model.rs", 12, "Order", Trait::Hash),
            candidate("/w/src/api.rs", 3, "Shown", Trait::Debug),
        ];
        assert_eq!(kept(&[], Path::new("/w"), false), "");
        assert_eq!(
            kept(
                &[(&all[2], "type does not implement `Debug`")],
                Path::new("/w"),
                false
            ),
            "\
1 derive is kept because the compiler warns without it:
src/api.rs:3  Shown  Debug  type does not implement `Debug`
"
        );
        let rows = [
            (&all[0], "field `id` is never read"),
            (&all[1], "field `id` is never read"),
            (&all[2], "type does not implement `Debug`"),
        ];
        assert_eq!(
            kept(&rows, Path::new("/w"), false),
            "\
3 derives are kept because the compiler warns without them:
src/model.rs:12  Order  PartialEq, Hash  field `id` is never read
src/api.rs:3     Shown  Debug            type does not implement `Debug`
"
        );
        // With clippy, the warning can be one of clippy.
        assert!(kept(&rows, Path::new("/w"), true).starts_with(
            "3 derives are kept because the compiler or clippy warns without them:\n"
        ));
        assert!(
            kept(&rows[..1], Path::new("/w"), true)
                .starts_with("1 derive is kept because the compiler or clippy warns without it:\n")
        );
    }

    #[test]
    fn the_summary_counts() {
        assert_eq!(summary(37, 214, false), "37 of 214 derives can be removed");
        assert_eq!(summary(37, 214, true), "removed 37 of 214 derives");
        assert_eq!(
            summary(0, 214, false),
            "all 214 derives that were checked are used"
        );
        assert_eq!(summary(0, 1, true), "the 1 derive that was checked is used");
        assert_eq!(summary(1, 1, false), "1 of 1 derive can be removed");
    }
}
