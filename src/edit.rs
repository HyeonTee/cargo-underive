//! Removes derives from the text of a source file.
//!
//! Only the bytes of what is removed change. The file is never printed again from its
//! syntax tree, so comments, spacing and line breaks stay as they were (ADR-0004).

use std::collections::BTreeSet;
use std::ops::Range;

use crate::scan::{DeriveAttr, TypeDecl};

/// One derive in a scanned file: the type, the derive attribute on it, and the trait in
/// that attribute, each by its index in the result of [`crate::scan::scan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeriveRef {
    pub ty: usize,
    pub attr: usize,
    pub tr: usize,
}

/// Returns `source` without the derives in `remove`.
///
/// `types` is the scan of `source`. A derive attribute that loses all its traits is removed
/// whole, and a helper attribute is removed when the last derive it belongs to is.
pub fn remove(source: &str, types: &[TypeDecl], remove: &BTreeSet<DeriveRef>) -> String {
    let mut cuts: Vec<Range<usize>> = Vec::new();
    for (ty_index, ty) in types.iter().enumerate() {
        let gone = |attr: usize, tr: usize| {
            remove.contains(&DeriveRef {
                ty: ty_index,
                attr,
                tr,
            })
        };
        for (attr_index, attr) in ty.derive_attrs.iter().enumerate() {
            let gone: Vec<bool> = (0..attr.traits.len())
                .map(|tr| gone(attr_index, tr))
                .collect();
            cut_traits(source, attr, &gone, &mut cuts);
        }
        for helper in &ty.helpers {
            let mut removed_one = false;
            let mut kept_one = false;
            for (attr_index, attr) in ty.derive_attrs.iter().enumerate() {
                for (tr_index, derived) in attr.traits.iter().enumerate() {
                    if derived
                        .handled
                        .is_some_and(|t| helper.kind.owners().contains(&t))
                    {
                        if gone(attr_index, tr_index) {
                            removed_one = true;
                        } else {
                            kept_one = true;
                        }
                    }
                }
            }
            if removed_one && !kept_one {
                cuts.push(whole_attribute(source, &helper.span));
            }
        }
    }
    cuts.sort_by_key(|cut| cut.start);
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    for cut in cuts {
        debug_assert!(cut.start >= at, "cuts do not overlap");
        out.push_str(&source[at..cut.start]);
        at = cut.end;
    }
    out.push_str(&source[at..]);
    out
}

/// Adds the cuts that take the traits marked in `gone` out of one derive attribute.
fn cut_traits(source: &str, attr: &DeriveAttr, gone: &[bool], cuts: &mut Vec<Range<usize>>) {
    if gone.iter().all(|&g| g) {
        if !gone.is_empty() {
            cuts.push(whole_attribute(source, &attr.span));
        }
        return;
    }
    let traits = &attr.traits;
    let mut i = 0;
    while i < traits.len() {
        if !gone[i] {
            i += 1;
            continue;
        }
        // A run of removed traits, from `i` to `last`.
        let mut last = i;
        while last + 1 < traits.len() && gone[last + 1] {
            last += 1;
        }
        if last + 1 < traits.len() {
            // `A, B, C` without `A, B`: cut up to the start of `C`.
            cuts.push(traits[i].span.start..traits[last + 1].span.start);
        } else {
            // `A, B, C` without `B, C`: cut from the end of `A`, which keeps a trailing
            // comma or a line break before the `)` where it was.
            cuts.push(traits[i - 1].span.end..traits[last].span.end);
        }
        i = last + 1;
    }
}

/// The range to cut for an attribute that goes away: its whole line when nothing else is on
/// the line, and otherwise the attribute with the spaces after it.
fn whole_attribute(source: &str, span: &Range<usize>) -> Range<usize> {
    let bytes = source.as_bytes();
    let mut end = span.end;
    while end < bytes.len() && matches!(bytes[end], b' ' | b'\t') {
        end += 1;
    }
    let line_start = source[..span.start].rfind('\n').map_or(0, |i| i + 1);
    let alone_before = source[line_start..span.start].trim().is_empty();
    let line_end = match &bytes[end..] {
        [b'\r', b'\n', ..] => Some(end + 2),
        [b'\n', ..] => Some(end + 1),
        [] => Some(end),
        _ => None,
    };
    match line_end {
        Some(line_end) if alone_before => line_start..line_end,
        _ => span.start..end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::scan;
    use crate::testutil;

    /// Removes the derives named as `Type Trait` pairs.
    fn without(source: &str, named: &[(&str, &str)]) -> String {
        let types = scan(source).unwrap();
        let mut refs = BTreeSet::new();
        for &(ty_name, trait_name) in named {
            let before = refs.len();
            for (ty, decl) in types.iter().enumerate() {
                for (attr, derive_attr) in decl.derive_attrs.iter().enumerate() {
                    for (tr, derived) in derive_attr.traits.iter().enumerate() {
                        let last = derived.path.rsplit("::").next().unwrap();
                        if decl.name == ty_name && last == trait_name {
                            refs.insert(DeriveRef { ty, attr, tr });
                        }
                    }
                }
            }
            assert!(refs.len() > before, "no derive {ty_name} {trait_name}");
        }
        remove(source, &types, &refs)
    }

    #[test]
    fn nothing_to_remove_leaves_the_source_as_it_is() {
        let source = "#[derive( Debug ,Clone )]\r\nstruct A ;";
        assert_eq!(without(source, &[]), source);
    }

    #[test]
    fn one_trait_goes_with_its_comma() {
        let source = "#[derive(Debug, Clone, Eq)]\nstruct A;";
        assert_eq!(
            without(source, &[("A", "Debug")]),
            "#[derive(Clone, Eq)]\nstruct A;"
        );
        assert_eq!(
            without(source, &[("A", "Clone")]),
            "#[derive(Debug, Eq)]\nstruct A;"
        );
        assert_eq!(
            without(source, &[("A", "Eq")]),
            "#[derive(Debug, Clone)]\nstruct A;"
        );
        assert_eq!(
            without(source, &[("A", "Debug"), ("A", "Eq")]),
            "#[derive(Clone)]\nstruct A;"
        );
        assert_eq!(
            without(source, &[("A", "Clone"), ("A", "Eq")]),
            "#[derive(Debug)]\nstruct A;"
        );
    }

    #[test]
    fn a_trailing_comma_stays() {
        let source = "#[derive(Debug, Clone,)]\nstruct A;";
        assert_eq!(
            without(source, &[("A", "Clone")]),
            "#[derive(Debug,)]\nstruct A;"
        );
    }

    #[test]
    fn an_attribute_without_traits_goes_with_its_line() {
        let source = "/// Docs.\n    #[derive(Debug)]\n    struct A;\n";
        assert_eq!(
            without(source, &[("A", "Debug")]),
            "/// Docs.\n    struct A;\n"
        );
    }

    #[test]
    fn a_line_with_something_else_on_it_stays() {
        assert_eq!(
            without("#[derive(Debug)] struct A;", &[("A", "Debug")]),
            "struct A;"
        );
        assert_eq!(
            without("#[derive(Debug)] // why\nstruct A;", &[("A", "Debug")]),
            "// why\nstruct A;"
        );
        assert_eq!(
            without(
                "#[allow(dead_code)] #[derive(Debug)]\nstruct A;",
                &[("A", "Debug")]
            ),
            "#[allow(dead_code)] \nstruct A;"
        );
    }

    #[test]
    fn windows_line_endings_are_kept() {
        let source =
            "#[derive(Debug)]\r\n#[derive(\r\n    Clone,\r\n    Eq,\r\n)]\r\nstruct A;\r\n";
        assert_eq!(
            without(source, &[("A", "Debug"), ("A", "Eq")]),
            "#[derive(\r\n    Clone,\r\n)]\r\nstruct A;\r\n"
        );
    }

    #[test]
    fn a_helper_goes_with_the_last_derive_it_belongs_to() {
        let source = "\
#[derive(Serialize, Deserialize, Default)]
#[serde(tag = \"t\")]
enum E {
    #[default]
    #[serde(rename = \"a\")]
    A,
    B(#[serde(skip)] u8),
}
";
        let one = without(source, &[("E", "Serialize")]);
        assert_eq!(one, source.replace("Serialize, ", ""));

        let both = without(source, &[("E", "Serialize"), ("E", "Deserialize")]);
        assert_eq!(
            both,
            "\
#[derive(Default)]
enum E {
    #[default]
    A,
    B(u8),
}
"
        );

        let default = without(source, &[("E", "Default")]);
        assert_eq!(
            default,
            source
                .replace(", Default", "")
                .replace("    #[default]\n", "")
        );
    }

    #[test]
    fn a_helper_of_a_derive_that_is_out_of_scope_stays() {
        let source = "#[derive(Debug, other::Default)]\nenum E { #[default] A }";
        assert_eq!(
            without(source, &[("E", "Debug")]),
            "#[derive(other::Default)]\nenum E { #[default] A }"
        );
    }

    /// The traits left on the first type, in order.
    fn traits_left(source: &str) -> Vec<String> {
        let types = scan(source).unwrap_or_else(|e| panic!("{e}\n{source}"));
        types
            .first()
            .into_iter()
            .flat_map(|t| &t.derive_attrs)
            .flat_map(|a| &a.traits)
            .map(|t| t.path.clone())
            .collect()
    }

    #[test]
    fn every_subset_of_an_attribute_can_be_removed() {
        let shapes = [
            "#[derive(Debug, Clone, Eq, Hash)]\nstruct A;",
            "#[derive(Debug,Clone,Eq,Hash,)] struct A;",
            "#[derive(\n    Debug,\n    Clone,\n    Eq,\n    Hash,\n)]\nstruct A;",
            "#[derive(\n    Debug, Clone,\n    Eq, Hash\n)]\nstruct A;",
            "#[derive( Debug , Clone )]\n#[derive(Eq)] #[derive(Hash)]\nstruct A;",
        ];
        let all = ["Debug", "Clone", "Eq", "Hash"];
        for shape in shapes {
            for mask in 0u8..16 {
                let named: Vec<(&str, &str)> = (0..4)
                    .filter(|bit| mask & (1 << bit) != 0)
                    .map(|bit| ("A", all[bit]))
                    .collect();
                let kept: Vec<&str> = (0..4)
                    .filter(|bit| mask & (1 << bit) == 0)
                    .map(|bit| all[bit])
                    .collect();
                let edited = without(shape, &named);
                assert_eq!(traits_left(&edited), kept, "{shape}\n->\n{edited}");
                assert!(edited.ends_with("struct A;"));
            }
        }
    }

    /// The derives of a fixture file that its `unused.txt` lists.
    fn unused_refs(
        fixture: &std::path::Path,
        file: &std::path::Path,
        types: &[TypeDecl],
    ) -> BTreeSet<DeriveRef> {
        let relative = testutil::slashes(file.strip_prefix(fixture).unwrap());
        let unused = testutil::unused(fixture);
        let mut refs = BTreeSet::new();
        for (ty, decl) in types.iter().enumerate() {
            for (attr, derive_attr) in decl.derive_attrs.iter().enumerate() {
                for (tr, derived) in derive_attr.traits.iter().enumerate() {
                    let listed = derived.handled.is_some_and(|handled| {
                        unused.iter().any(|(f, t, name)| {
                            *f == relative && *t == decl.name && name == handled.name()
                        })
                    });
                    if listed {
                        refs.insert(DeriveRef { ty, attr, tr });
                    }
                }
            }
        }
        refs
    }

    #[test]
    fn the_formatting_fixture_becomes_its_fixed_file() {
        let fixture = testutil::fixture("formatting");
        let file = fixture.join("src/lib.rs");
        let source = std::fs::read_to_string(&file).unwrap();
        let types = scan(&source).unwrap();
        let edited = remove(&source, &types, &unused_refs(&fixture, &file, &types));
        let fixed = std::fs::read_to_string(fixture.join("fixed/src/lib.rs")).unwrap();
        assert_eq!(edited, fixed);
    }

    #[test]
    fn every_fixture_loses_exactly_its_unused_derives() {
        for fixture in testutil::fixtures() {
            for file in testutil::rust_files(&fixture) {
                let source = std::fs::read_to_string(&file).unwrap();
                let types = scan(&source).unwrap();
                let refs = unused_refs(&fixture, &file, &types);
                let edited = remove(&source, &types, &refs);

                let mut expected: Vec<(String, String)> = Vec::new();
                for (ty, decl) in types.iter().enumerate() {
                    for (attr, derive_attr) in decl.derive_attrs.iter().enumerate() {
                        for (tr, derived) in derive_attr.traits.iter().enumerate() {
                            if !refs.contains(&DeriveRef { ty, attr, tr }) {
                                expected.push((decl.name.clone(), derived.path.clone()));
                            }
                        }
                    }
                }
                let after =
                    scan(&edited).unwrap_or_else(|e| panic!("{}: {e}\n{edited}", file.display()));
                let left: Vec<(String, String)> = after
                    .iter()
                    .flat_map(|t| {
                        t.derive_attrs
                            .iter()
                            .flat_map(|a| &a.traits)
                            .map(|d| (t.name.clone(), d.path.clone()))
                    })
                    .collect();
                assert_eq!(left, expected, "{}", file.display());
            }
        }
    }

    /// Edits the tree at `UNDERIVE_APPLY` in place: every fixture in it loses the derives of
    /// its `unused.txt`. Run on a copy of `tests/fixtures`, then compile the copy.
    #[test]
    #[ignore = "a development aid, run by hand"]
    fn apply() {
        let root = std::path::PathBuf::from(std::env::var("UNDERIVE_APPLY").unwrap());
        for entry in std::fs::read_dir(&root).unwrap() {
            let fixture = entry.unwrap().path();
            if !fixture.join("unused.txt").exists() {
                continue;
            }
            for file in testutil::rust_files(&fixture) {
                let source = std::fs::read_to_string(&file).unwrap();
                let types = scan(&source).unwrap();
                let edited = remove(&source, &types, &unused_refs(&fixture, &file, &types));
                std::fs::write(&file, edited).unwrap();
            }
        }
    }
}
