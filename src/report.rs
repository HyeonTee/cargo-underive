//! The text that is printed for the unused derives.

use std::path::Path;

use crate::workspace::Candidate;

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
    pub candidates: usize,
    pub rounds: usize,
    pub fixed: bool,
    pub imports_removed: usize,
    pub unused: Vec<&'a Candidate>,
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
    serde_json::json!({
        "workspace_root": result.workspace_root.to_string_lossy(),
        "configurations": result.configurations,
        "candidates": result.candidates,
        "rounds": result.rounds,
        "fixed": result.fixed,
        "imports_removed": result.imports_removed,
        "unused": unused,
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
        let result = Result {
            workspace_root: Path::new("/w"),
            configurations: &configurations,
            candidates: 7,
            rounds: 3,
            fixed: false,
            imports_removed: 0,
            unused: all.iter().collect(),
        };
        let value: serde_json::Value = serde_json::from_str(&json(&result)).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "workspace_root": "/w",
                "configurations": ["default features", "all features"],
                "candidates": 7,
                "rounds": 3,
                "fixed": false,
                "imports_removed": 0,
                "unused": [
                    {"file": "src/model.rs", "line": 12, "type": "Order", "trait": "Hash"},
                    {"file": "src/model.rs", "line": 12, "type": "Order", "trait": "PartialOrd"},
                ],
            })
        );
        assert!(!json(&result).contains('\n'));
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
