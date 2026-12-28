//! Removes the imports that removed derives leave unused.
//!
//! `use serde::Serialize;` is only there for `#[derive(Serialize)]`. Once the derive is gone
//! the compiler warns about the import and proposes the edit that removes it. `--fix`
//! applies those proposals, for the warnings that were not there before it ran.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::PathBuf;

use crate::check::{Check, Diagnostic};
use crate::workspace::{self, BuildError, Workspace};

/// What tells one unused-import warning from another across edits: the file and the
/// message, which names the import. Line numbers move when derives are removed.
pub type Key = (PathBuf, String);

fn key(warning: &Diagnostic) -> Option<Key> {
    let primary = warning.spans.iter().find(|s| s.is_primary)?;
    Some((primary.file_name.clone(), warning.message.clone()))
}

/// The keys of the warnings, to remember which were there before the search.
pub fn keys(warnings: &[Diagnostic]) -> BTreeSet<Key> {
    warnings.iter().filter_map(key).collect()
}

/// The byte ranges to cut from each file to remove the imports the warnings are about.
///
/// A warning is skipped when it is in `known`, when its file is not in `files`, and when
/// the compiler's proposal is anything other than removing text that it marks as safe to
/// apply. The second number is how many warnings the cuts answer.
pub fn cuts(
    warnings: &[Diagnostic],
    known: &BTreeSet<Key>,
    files: &BTreeSet<PathBuf>,
) -> (BTreeMap<PathBuf, BTreeSet<(usize, usize)>>, usize) {
    let mut cuts: BTreeMap<PathBuf, BTreeSet<(usize, usize)>> = BTreeMap::new();
    let mut answered = BTreeSet::new();
    for warning in warnings {
        let Some(key) = key(warning) else { continue };
        if known.contains(&key) || !files.contains(&key.0) {
            continue;
        }
        let proposed: Vec<_> = warning
            .children
            .iter()
            .flat_map(|child| &child.spans)
            .filter(|span| span.suggested_replacement.is_some())
            .collect();
        let removal_only = proposed.iter().all(|span| {
            span.suggested_replacement.as_deref() == Some("")
                && span.suggestion_applicability.as_deref() == Some("MachineApplicable")
                && span.file_name == key.0
        });
        if proposed.is_empty() || !removal_only {
            continue;
        }
        let ranges = cuts.entry(key.0.clone()).or_default();
        ranges.extend(proposed.iter().map(|span| (span.byte_start, span.byte_end)));
        answered.insert(key);
    }
    (cuts, answered.len())
}

/// Returns `text` without the ranges.
///
/// A line that a cut leaves with nothing but spaces goes whole. Where whole lines go from
/// under a blank line or the `{` that opens a block, the blank line after them goes too, so
/// an import block that disappears does not leave a gap.
pub fn apply(text: &str, cuts: &BTreeSet<(usize, usize)>) -> String {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for &(start, end) in cuts {
        let valid = start <= end
            && end <= text.len()
            && text.is_char_boundary(start)
            && text.is_char_boundary(end);
        match ranges.last_mut() {
            _ if !valid => {}
            Some(last) if start <= last.end => last.end = last.end.max(end),
            _ => ranges.push(start..end),
        }
    }
    let blank = |part: &str| part.chars().all(|c| c == ' ' || c == '\t');
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for mut range in ranges {
        let line_start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = text[range.end..]
            .find('\n')
            .map_or(text.len(), |i| range.end + i + 1);
        let rest_of_line = text[range.end..line_end].trim_end_matches(['\r', '\n']);
        let ends_a_line = text[range.start..range.end].ends_with('\n');
        if blank(&text[line_start..range.start]) && (ends_a_line || blank(rest_of_line)) {
            range.start = line_start;
            if !ends_a_line {
                range.end = line_end;
            }
        }
        if range.start < at {
            continue;
        }
        out.push_str(&text[at..range.start]);
        at = range.end;
        let whole_lines = range.start == line_start && text[..range.end].ends_with('\n');
        let before = out.trim_end_matches([' ', '\t']);
        let opens = before.is_empty()
            || before.ends_with("\n\n")
            || before.ends_with("\n\r\n")
            || before.ends_with("{\n")
            || before.ends_with("{\r\n");
        if whole_lines && opens && blank(&out[before.len()..]) {
            let rest = &text[at..];
            at += if rest.starts_with("\r\n") {
                2
            } else if rest.starts_with('\n') {
                1
            } else {
                0
            };
        }
    }
    out.push_str(&text[at..]);
    out
}

/// Removes the newly unused imports from the files with the given indexes, which `--fix`
/// has just edited, and returns how many warnings that answered.
///
/// The workspace is compiled before, to get the warnings, and after, to see that it still
/// compiles. An import is removed when every check configuration that compiles its file
/// warns about it. It can still be unused in one target and used in another, such as a
/// library's own tests, so a file whose cleanup breaks a compile gets its imports back.
pub fn clean(
    checks: &[Check],
    workspace: &Workspace,
    edited: &BTreeSet<usize>,
    known: &BTreeSet<Key>,
) -> Result<usize, BuildError> {
    let mut outcomes = Vec::new();
    for check in checks {
        let outcome = check.run().map_err(BuildError::Check)?;
        if !outcome.success {
            return Ok(0);
        }
        outcomes.push(outcome);
    }
    let everywhere = |warning: &&Diagnostic| {
        key(warning).is_some_and(|key| {
            outcomes
                .iter()
                .all(|o| !o.compiled.contains(&key.0) || keys(&o.unused_imports).contains(&key))
        })
    };
    let warnings: Vec<Diagnostic> = outcomes
        .iter()
        .flat_map(|o| &o.unused_imports)
        .filter(everywhere)
        .cloned()
        .collect();
    let paths: BTreeSet<PathBuf> = edited
        .iter()
        .map(|&i| workspace.files[i].path.clone())
        .collect();
    let (cuts, _) = cuts(&warnings, known, &paths);

    // For each file that is cleaned: its index, and its text before and after.
    let mut cleaned: BTreeMap<PathBuf, (usize, String, String)> = BTreeMap::new();
    for &index in edited {
        let path = &workspace.files[index].path;
        let Some(ranges) = cuts.get(path) else {
            continue;
        };
        let before = std::fs::read_to_string(path).map_err(|e| BuildError::Io(path.clone(), e))?;
        let after = apply(&before, ranges);
        if after != before {
            cleaned.insert(path.clone(), (index, before, after));
        }
    }
    let write = |path: &PathBuf, text: &str| {
        std::fs::write(path, text).map_err(|e| BuildError::Io(path.clone(), e))
    };
    for (path, (_, _, after)) in &cleaned {
        write(path, after)?;
    }

    while !cleaned.is_empty() {
        let edited: Vec<(&PathBuf, &PathBuf)> = cleaned
            .iter()
            .map(|(path, (index, _, _))| (path, &workspace.files[*index].manifest))
            .collect();
        let mut touch = || {
            cleaned
                .iter()
                .try_for_each(|(path, (_, _, after))| write(path, after))
        };
        let verified = workspace::run_all_after_edit(checks, &edited, &mut touch)?;
        if verified.success {
            break;
        }
        // Give the imports back where the errors are, or everywhere if they are elsewhere.
        let mut broken: BTreeSet<PathBuf> = verified
            .errors
            .iter()
            .flat_map(|e| &e.spans)
            .filter(|span| span.is_primary && cleaned.contains_key(&span.file_name))
            .map(|span| span.file_name.clone())
            .collect();
        if broken.is_empty() {
            broken = cleaned.keys().cloned().collect();
        }
        for path in broken {
            if let Some((_, before, _)) = cleaned.remove(&path) {
                write(&path, &before)?;
            }
        }
    }

    let kept: BTreeSet<PathBuf> = cleaned.into_keys().collect();
    Ok(self::cuts(&warnings, known, &kept).1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{Code, Span};

    /// A warning about `import` in `file` whose proposal removes the given ranges.
    fn warning(file: &str, import: &str, ranges: &[(usize, usize)]) -> Diagnostic {
        let diagnostic = |message: &str, spans| Diagnostic {
            message: message.to_owned(),
            code: Some(Code {
                code: "unused_imports".into(),
            }),
            level: "warning".into(),
            spans,
            children: Vec::new(),
        };
        let primary = Span {
            file_name: file.into(),
            is_primary: true,
            ..Span::default()
        };
        let proposed = ranges
            .iter()
            .map(|&(byte_start, byte_end)| Span {
                file_name: file.into(),
                byte_start,
                byte_end,
                is_primary: true,
                suggested_replacement: Some(String::new()),
                suggestion_applicability: Some("MachineApplicable".into()),
                ..Span::default()
            })
            .collect();
        let mut warning = diagnostic(&format!("unused import: `{import}`"), vec![primary]);
        warning
            .children
            .push(diagnostic("remove the whole `use` item", proposed));
        warning
    }

    fn files(paths: &[&str]) -> BTreeSet<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    fn set(ranges: &[(usize, usize)]) -> BTreeSet<(usize, usize)> {
        ranges.iter().copied().collect()
    }

    #[test]
    fn the_proposed_ranges_are_collected_per_file() {
        let warnings = [
            warning("/w/a.rs", "serde::Serialize", &[(0, 22)]),
            warning("/w/a.rs", "Debug", &[(40, 47), (39, 40), (54, 55)]),
            warning("/w/b.rs", "Hash", &[(5, 9)]),
        ];
        let (cuts, answered) = cuts(&warnings, &BTreeSet::new(), &files(&["/w/a.rs", "/w/b.rs"]));
        assert_eq!(answered, 3);
        assert_eq!(
            cuts[&PathBuf::from("/w/a.rs")],
            set(&[(0, 22), (39, 40), (40, 47), (54, 55)])
        );
        assert_eq!(cuts[&PathBuf::from("/w/b.rs")], set(&[(5, 9)]));
    }

    #[test]
    fn a_warning_reported_for_two_targets_counts_once() {
        let warnings = [
            warning("/w/a.rs", "Hash", &[(5, 9)]),
            warning("/w/a.rs", "Hash", &[(5, 9)]),
        ];
        let (cuts, answered) = cuts(&warnings, &BTreeSet::new(), &files(&["/w/a.rs"]));
        assert_eq!(answered, 1);
        assert_eq!(cuts[&PathBuf::from("/w/a.rs")], set(&[(5, 9)]));
    }

    #[test]
    fn a_warning_that_was_there_before_is_left_alone() {
        let old = warning("/w/a.rs", "Hash", &[(5, 9)]);
        let new = warning("/w/a.rs", "Debug", &[(20, 30)]);
        let (cuts, answered) = cuts(&[old.clone(), new], &keys(&[old]), &files(&["/w/a.rs"]));
        assert_eq!(answered, 1);
        assert_eq!(cuts[&PathBuf::from("/w/a.rs")], set(&[(20, 30)]));
    }

    #[test]
    fn a_warning_in_a_file_that_was_not_edited_is_left_alone() {
        let warnings = [warning("/w/other.rs", "Hash", &[(5, 9)])];
        let (cuts, answered) = cuts(&warnings, &BTreeSet::new(), &files(&["/w/a.rs"]));
        assert!(cuts.is_empty());
        assert_eq!(answered, 0);
    }

    #[test]
    fn a_proposal_that_is_not_a_safe_removal_is_left_alone() {
        let mut replaces = warning("/w/a.rs", "Hash", &[(5, 9)]);
        replaces.children[0].spans[0].suggested_replacement = Some("Other".into());
        let mut unsure = warning("/w/a.rs", "Debug", &[(5, 9)]);
        unsure.children[0].spans[0].suggestion_applicability = Some("MaybeIncorrect".into());
        let nothing = warning("/w/a.rs", "Clone", &[]);
        let (cuts, answered) = cuts(
            &[replaces, unsure, nothing],
            &BTreeSet::new(),
            &files(&["/w/a.rs"]),
        );
        assert!(cuts.is_empty());
        assert_eq!(answered, 0);
    }

    #[test]
    fn one_name_is_cut_from_a_list() {
        let text = "use std::fmt::{Debug, Display};\n";
        //          0         1         2
        //          0123456789012345678901234567890
        assert_eq!(
            apply(text, &set(&[(15, 22), (14, 15), (29, 30)])),
            "use std::fmt::Display;\n"
        );
    }

    #[test]
    fn a_whole_item_is_cut_with_its_line() {
        let text = "use a::A;\nuse b::B;\nuse c::C;\n";
        assert_eq!(apply(text, &set(&[(10, 20)])), "use a::A;\nuse c::C;\n");
    }

    #[test]
    fn an_import_block_that_disappears_leaves_one_blank_line() {
        let text = "//! Docs.\n\nuse serde::Serialize;\n\npub struct A;\n";
        assert_eq!(
            apply(text, &set(&[(11, 33)])),
            "//! Docs.\n\npub struct A;\n"
        );
        let first = "use serde::Serialize;\n\npub struct A;\n";
        assert_eq!(apply(first, &set(&[(0, 22)])), "pub struct A;\n");
        let crlf = "//! Docs.\r\n\r\nuse a::A;\r\n\r\npub struct B;\r\n";
        assert_eq!(
            apply(crlf, &set(&[(13, 24)])),
            "//! Docs.\r\n\r\npub struct B;\r\n"
        );
    }

    #[test]
    fn an_indented_import_goes_with_its_line() {
        let text = "mod m {\n    use a::A;\n    use b::B;\n\n    struct C;\n}\n";
        //          0          1          2
        //          01234567 89012345678901 234567
        assert_eq!(
            apply(text, &set(&[(12, 21)])),
            "mod m {\n    use b::B;\n\n    struct C;\n}\n"
        );
        let only = "mod m {\n    use a::A;\n\n    struct C;\n}\n";
        assert_eq!(
            apply(only, &set(&[(12, 21)])),
            "mod m {\n    struct C;\n}\n"
        );
    }

    #[test]
    fn a_line_that_keeps_something_stays() {
        let text = "use a::A; use b::B;\n";
        assert_eq!(apply(text, &set(&[(0, 9)])), " use b::B;\n");
    }

    #[test]
    fn a_block_that_keeps_an_import_keeps_its_blank_lines() {
        let text = "//! Docs.\n\nuse a::A;\nuse b::B;\n\npub struct C;\n";
        assert_eq!(
            apply(text, &set(&[(11, 21)])),
            "//! Docs.\n\nuse b::B;\n\npub struct C;\n"
        );
    }

    #[test]
    fn overlapping_and_impossible_ranges_do_no_harm() {
        let text = "abcdefghij";
        assert_eq!(
            apply(text, &set(&[(2, 5), (4, 7), (9, 40), (8, 3)])),
            "abhij"
        );
        assert_eq!(apply("한글", &set(&[(1, 2)])), "한글");
    }
}
