//! Finds the derives in a source file and where they are written.
//!
//! Every position is a byte range in the source text, so that the edits can be made on the
//! text itself and leave the rest of the file exactly as it was (ADR-0004).

use std::ops::Range;

use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{AttrStyle, Attribute, Fields, Meta, Path, Token, Visibility};

/// A trait whose derive cargo-underive handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Trait {
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
}

impl Trait {
    pub const ALL: [Trait; 11] = [
        Trait::Debug,
        Trait::Clone,
        Trait::Copy,
        Trait::PartialEq,
        Trait::Eq,
        Trait::PartialOrd,
        Trait::Ord,
        Trait::Hash,
        Trait::Default,
        Trait::Serialize,
        Trait::Deserialize,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Trait::Debug => "Debug",
            Trait::Clone => "Clone",
            Trait::Copy => "Copy",
            Trait::PartialEq => "PartialEq",
            Trait::Eq => "Eq",
            Trait::PartialOrd => "PartialOrd",
            Trait::Ord => "Ord",
            Trait::Hash => "Hash",
            Trait::Default => "Default",
            Trait::Serialize => "Serialize",
            Trait::Deserialize => "Deserialize",
        }
    }

    pub fn from_name(name: &str) -> Option<Trait> {
        Trait::ALL.into_iter().find(|t| t.name() == name)
    }

    /// Reads a path written in a derive attribute. `Clone`, `std::clone::Clone` and
    /// `serde::Serialize` are handled. A path into any other crate is not, even if it ends
    /// in a handled name, because that derive is a different macro.
    fn from_path(path: &Path) -> Option<Trait> {
        let first = path.segments.first()?.ident.to_string();
        let last = path.segments.last()?.ident.to_string();
        let handled = path.segments.len() == 1
            || matches!(first.as_str(), "std" | "core" | "serde" | "serde_derive");
        if handled {
            Trait::from_name(&last)
        } else {
            None
        }
    }
}

/// The kinds of helper attribute that are removed with their derive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Helper {
    /// `#[serde(...)]`, for `Serialize` and `Deserialize`.
    Serde,
    /// `#[default]` on an enum variant, for `Default`.
    Default,
}

impl Helper {
    /// The derives that give the attribute its meaning. It stays while any of them stays.
    pub fn owners(self) -> &'static [Trait] {
        match self {
            Helper::Serde => &[Trait::Serialize, Trait::Deserialize],
            Helper::Default => &[Trait::Default],
        }
    }
}

/// What a `#[cfg(...)]` asks for before the code under it is compiled. A compile says
/// nothing about code that it left out, so this decides which compile has to see a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Condition {
    /// No `#[cfg]`, or only `test`: every compile of all targets sees the code.
    Always,
    /// Only features, joined by `all` or `any`: a compile with all features sees the code.
    Features,
    /// Anything else, such as a platform or `not(...)`: no compile is known to see it.
    Other,
}

impl Condition {
    /// The condition of an item with these attributes.
    fn of(attrs: &[Attribute]) -> Condition {
        attrs
            .iter()
            .filter(|attr| attr.path().is_ident("cfg"))
            .map(|attr| {
                attr.parse_args::<Meta>()
                    .map_or(Condition::Other, |meta| Condition::of_predicate(&meta))
            })
            .max()
            .unwrap_or(Condition::Always)
    }

    fn of_predicate(predicate: &Meta) -> Condition {
        match predicate {
            Meta::Path(path) if path.is_ident("test") => Condition::Always,
            Meta::NameValue(pair) if pair.path.is_ident("feature") => Condition::Features,
            Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => list
                .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
                .map_or(Condition::Other, |parts| {
                    parts
                        .iter()
                        .map(Condition::of_predicate)
                        .max()
                        .unwrap_or(Condition::Always)
                }),
            _ => Condition::Other,
        }
    }
}

/// A struct, enum or union that has at least one derive attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDecl {
    pub name: String,
    /// Written with plain `pub`. `pub(crate)` and the like are not public (ADR-0003).
    pub public: bool,
    /// The strongest condition on the type or on something it is written inside.
    pub condition: Condition,
    pub derive_attrs: Vec<DeriveAttr>,
    /// On the type, its fields, its variants and their fields.
    pub helpers: Vec<HelperAttr>,
}

/// One `#[derive(...)]` attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeriveAttr {
    /// From `#` to `]`.
    pub span: Range<usize>,
    /// The line of the `#`, starting at 1.
    pub line: usize,
    pub traits: Vec<DerivedTrait>,
}

/// One trait named in a derive attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedTrait {
    /// As written, without whitespace: `Clone` or `serde::Serialize`.
    pub path: String,
    /// `None` when the trait is out of scope. Such a derive is never touched.
    pub handled: Option<Trait>,
    pub span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperAttr {
    pub kind: Helper,
    /// From `#` to `]`.
    pub span: Range<usize>,
}

/// The source is not a Rust file that `syn` can parse.
#[derive(Debug)]
pub struct ScanError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ScanError {}

/// Returns the types in `source` that have a derive attribute, in source order.
///
/// A derive that is not written directly on a type is not returned: one inside a macro
/// definition or a macro call, and one behind `cfg_attr`.
pub fn scan(source: &str) -> Result<Vec<TypeDecl>, ScanError> {
    let file = syn::parse_file(source).map_err(|e| ScanError {
        line: e.span().start().line,
        message: e.to_string(),
    })?;
    let mut collector = Collector {
        offsets: Offsets::new(source),
        types: Vec::new(),
        conditions: vec![Condition::of(&file.attrs)],
    };
    collector.visit_file(&file);
    Ok(collector.types)
}

struct Collector<'s> {
    offsets: Offsets<'s>,
    types: Vec<TypeDecl>,
    /// The conditions of the file and of the items around the current one.
    conditions: Vec<Condition>,
}

impl Collector<'_> {
    fn add(
        &mut self,
        name: &syn::Ident,
        vis: &Visibility,
        attrs: &[Attribute],
        inner: &[&[Attribute]],
    ) {
        let derive_attrs: Vec<DeriveAttr> =
            attrs.iter().filter_map(|a| self.derive_attr(a)).collect();
        if derive_attrs.is_empty() {
            return;
        }
        let mut helpers = Vec::new();
        for attr in attrs.iter().chain(inner.iter().copied().flatten()) {
            let kind = match &attr.meta {
                meta if meta.path().is_ident("serde") => Helper::Serde,
                Meta::Path(path) if path.is_ident("default") => Helper::Default,
                _ => continue,
            };
            if matches!(attr.style, AttrStyle::Outer) {
                helpers.push(HelperAttr {
                    kind,
                    span: self.attr_span(attr),
                });
            }
        }
        self.types.push(TypeDecl {
            name: name.to_string(),
            public: matches!(vis, Visibility::Public(_)),
            condition: self
                .conditions
                .iter()
                .copied()
                .max()
                .unwrap_or(Condition::Always),
            derive_attrs,
            helpers,
        });
    }

    fn derive_attr(&self, attr: &Attribute) -> Option<DeriveAttr> {
        if !matches!(attr.style, AttrStyle::Outer) || !attr.path().is_ident("derive") {
            return None;
        }
        let paths = attr
            .parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)
            .ok()?;
        let traits = paths
            .iter()
            .map(|path| {
                let first = path.segments.first().expect("a path has a segment");
                let last = path.segments.last().expect("a path has a segment");
                let start = match &path.leading_colon {
                    Some(colons) => colons.spans[0],
                    None => first.ident.span(),
                };
                let mut written: String = path
                    .segments
                    .iter()
                    .map(|s| s.ident.to_string())
                    .collect::<Vec<_>>()
                    .join("::");
                if path.leading_colon.is_some() {
                    written.insert_str(0, "::");
                }
                DerivedTrait {
                    path: written,
                    handled: Trait::from_path(path),
                    span: self.offsets.between(start, last.ident.span()),
                }
            })
            .collect();
        Some(DeriveAttr {
            span: self.attr_span(attr),
            line: attr.pound_token.span.start().line,
            traits,
        })
    }

    fn attr_span(&self, attr: &Attribute) -> Range<usize> {
        self.offsets
            .between(attr.pound_token.span, attr.bracket_token.span.close())
    }
}

fn field_attrs(fields: &Fields) -> impl Iterator<Item = &[Attribute]> {
    fields.iter().map(|f| f.attrs.as_slice())
}

impl<'ast> Visit<'ast> for Collector<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        use syn::Item;
        let attrs: &[Attribute] = match item {
            Item::Const(i) => &i.attrs,
            Item::Enum(i) => &i.attrs,
            Item::Fn(i) => &i.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Mod(i) => &i.attrs,
            Item::Static(i) => &i.attrs,
            Item::Struct(i) => &i.attrs,
            Item::Trait(i) => &i.attrs,
            Item::Union(i) => &i.attrs,
            _ => &[],
        };
        self.conditions.push(Condition::of(attrs));
        visit::visit_item(self, item);
        self.conditions.pop();
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.conditions.push(Condition::of(&item.attrs));
        visit::visit_impl_item_fn(self, item);
        self.conditions.pop();
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        self.conditions.push(Condition::of(&item.attrs));
        visit::visit_trait_item_fn(self, item);
        self.conditions.pop();
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        let inner: Vec<&[Attribute]> = field_attrs(&item.fields).collect();
        self.add(&item.ident, &item.vis, &item.attrs, &inner);
        visit::visit_item_struct(self, item);
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        let mut inner: Vec<&[Attribute]> = Vec::new();
        for variant in &item.variants {
            inner.push(&variant.attrs);
            inner.extend(field_attrs(&variant.fields));
        }
        self.add(&item.ident, &item.vis, &item.attrs, &inner);
        visit::visit_item_enum(self, item);
    }

    fn visit_item_union(&mut self, item: &'ast syn::ItemUnion) {
        let inner: Vec<&[Attribute]> = item
            .fields
            .named
            .iter()
            .map(|f| f.attrs.as_slice())
            .collect();
        self.add(&item.ident, &item.vis, &item.attrs, &inner);
        visit::visit_item_union(self, item);
    }
}

/// Turns the line and column of a span into a byte offset in the source.
///
/// `proc_macro2` counts columns in characters, so the offset is found by walking the line.
struct Offsets<'s> {
    source: &'s str,
    /// The byte offset at which each line starts.
    line_starts: Vec<usize>,
}

impl<'s> Offsets<'s> {
    fn new(source: &'s str) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(source.match_indices('\n').map(|(i, _)| i + 1));
        Offsets {
            source,
            line_starts,
        }
    }

    fn offset(&self, at: proc_macro2::LineColumn) -> usize {
        let start = self.line_starts[at.line - 1];
        let line = &self.source[start..];
        let within = line
            .char_indices()
            .nth(at.column)
            .map_or(line.len(), |(i, _)| i);
        start + within
    }

    /// From the start of `first` to the end of `last`.
    fn between(&self, first: Span, last: Span) -> Range<usize> {
        self.offset(first.start())..self.offset(last.end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    fn only(source: &str) -> TypeDecl {
        let mut types = scan(source).unwrap();
        assert_eq!(types.len(), 1, "{types:#?}");
        types.remove(0)
    }

    fn names(attr: &DeriveAttr) -> Vec<&str> {
        attr.traits.iter().map(|t| t.path.as_str()).collect()
    }

    #[test]
    fn spans_cover_the_attribute_and_each_trait() {
        let source = "#[derive(Debug, Clone)]\nstruct A;\n";
        let ty = only(source);
        assert_eq!(ty.name, "A");
        let attr = &ty.derive_attrs[0];
        assert_eq!(&source[attr.span.clone()], "#[derive(Debug, Clone)]");
        assert_eq!(attr.line, 1);
        let written: Vec<&str> = attr
            .traits
            .iter()
            .map(|t| &source[t.span.clone()])
            .collect();
        assert_eq!(written, ["Debug", "Clone"]);
    }

    #[test]
    fn spans_are_bytes_after_text_that_is_not_ascii() {
        let source = "/// 주문 — 한 건\n#[derive(Clone)] struct 주문(u8); /* é */ #[derive( Debug )] struct B;\n";
        let types = scan(source).unwrap();
        assert_eq!(types[0].name, "주문");
        assert_eq!(
            &source[types[0].derive_attrs[0].span.clone()],
            "#[derive(Clone)]"
        );
        assert_eq!(
            &source[types[1].derive_attrs[0].span.clone()],
            "#[derive( Debug )]"
        );
        assert_eq!(
            &source[types[1].derive_attrs[0].traits[0].span.clone()],
            "Debug"
        );
        assert_eq!(types[1].derive_attrs[0].line, 2);
    }

    #[test]
    fn spans_hold_with_windows_line_endings() {
        let source = "// é\r\n#[derive(\r\n    Debug,\r\n    Clone,\r\n)]\r\nstruct A;\r\n";
        let ty = only(source);
        let attr = &ty.derive_attrs[0];
        assert_eq!(
            &source[attr.span.clone()],
            "#[derive(\r\n    Debug,\r\n    Clone,\r\n)]"
        );
        assert_eq!(&source[attr.traits[1].span.clone()], "Clone");
    }

    #[test]
    fn a_type_keeps_all_its_derive_attributes() {
        let ty = only("#[derive(Clone)]\n#[allow(dead_code)]\n#[derive(Debug, Eq)]\nstruct A;");
        assert_eq!(ty.derive_attrs.len(), 2);
        assert_eq!(names(&ty.derive_attrs[0]), ["Clone"]);
        assert_eq!(names(&ty.derive_attrs[1]), ["Debug", "Eq"]);
        assert_eq!(ty.derive_attrs[1].line, 3);
    }

    #[test]
    fn paths_into_std_and_serde_are_handled() {
        let source = "#[derive(::std::fmt::Debug, core::clone::Clone, serde::Serialize, Deserialize)] struct A;";
        let ty = only(source);
        let attr = &ty.derive_attrs[0];
        assert_eq!(
            names(attr),
            [
                "::std::fmt::Debug",
                "core::clone::Clone",
                "serde::Serialize",
                "Deserialize"
            ]
        );
        let handled: Vec<_> = attr.traits.iter().map(|t| t.handled).collect();
        assert_eq!(
            handled,
            [
                Some(Trait::Debug),
                Some(Trait::Clone),
                Some(Trait::Serialize),
                Some(Trait::Deserialize)
            ]
        );
        assert_eq!(&source[attr.traits[0].span.clone()], "::std::fmt::Debug");
    }

    #[test]
    fn other_derives_are_kept_but_not_handled() {
        let ty = only("#[derive(thiserror::Error, derive_more::Debug, Builder, Clone)] struct A;");
        let handled: Vec<_> = ty.derive_attrs[0]
            .traits
            .iter()
            .map(|t| t.handled)
            .collect();
        assert_eq!(handled, [None, None, None, Some(Trait::Clone)]);
    }

    #[test]
    fn only_plain_pub_is_public() {
        let types = scan(
            "#[derive(Clone)] pub struct A;
             #[derive(Clone)] pub(crate) struct B;
             #[derive(Clone)] pub(in crate::x) struct C;
             #[derive(Clone)] struct D;",
        )
        .unwrap();
        let public: Vec<_> = types.iter().map(|t| t.public).collect();
        assert_eq!(public, [true, false, false, false]);
    }

    #[test]
    fn types_inside_modules_and_functions_are_found() {
        let types = scan(
            "mod m { #[derive(Clone)] pub struct InModule; }
             fn f() { #[derive(Debug)] enum InFunction { A } }
             impl X { fn g() { #[derive(Copy, Clone)] union InMethod { a: u8 } } }",
        )
        .unwrap();
        let found: Vec<_> = types.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(found, ["InModule", "InFunction", "InMethod"]);
    }

    #[test]
    fn the_condition_of_a_type_is_the_strongest_around_it() {
        use Condition::{Always, Features, Other};
        let types = scan(
            "#[derive(Clone)] struct Plain;
             #[cfg(test)] mod tests { #[derive(Clone)] struct InTests; }
             #[cfg(test)] #[derive(Clone)] struct ForTests;
             #[cfg(feature = \"x\")] #[derive(Clone)] struct Gated;
             #[cfg(all(feature = \"x\", any(feature = \"y\", test)))] #[derive(Clone)] struct Both;
             #[cfg(not(feature = \"x\"))] #[derive(Clone)] struct Without;
             #[cfg(all(feature = \"x\", unix))] #[derive(Clone)] struct Mixed;
             #[cfg(feature = \"x\")] mod m { #[cfg(windows)] mod n { #[derive(Clone)] struct Nested; } }
             #[cfg(unix)] mod u { mod n { #[derive(Clone)] struct InGatedModule; } }
             #[cfg(not(test))] fn f() { #[derive(Clone)] struct InGatedFunction; }
             impl X { #[cfg(feature = \"x\")] fn g() { #[derive(Clone)] struct InGatedMethod; } }
             #[derive(Clone)] struct After;",
        )
        .unwrap();
        let conditions: Vec<_> = types
            .iter()
            .map(|t| (t.name.as_str(), t.condition))
            .collect();
        assert_eq!(
            conditions,
            [
                ("Plain", Always),
                ("InTests", Always),
                ("ForTests", Always),
                ("Gated", Features),
                ("Both", Features),
                ("Without", Other),
                ("Mixed", Other),
                ("Nested", Other),
                ("InGatedModule", Other),
                ("InGatedFunction", Other),
                ("InGatedMethod", Features),
                ("After", Always),
            ]
        );
    }

    #[test]
    fn a_cfg_on_the_file_is_a_condition_on_every_type() {
        let types = scan("#![cfg(feature = \"x\")]\n#[derive(Clone)] struct A;").unwrap();
        assert_eq!(types[0].condition, Condition::Features);
        let types =
            scan("#![cfg(windows)]\n#[cfg(feature = \"x\")] #[derive(Clone)] struct A;").unwrap();
        assert_eq!(types[0].condition, Condition::Other);
    }

    #[test]
    fn types_without_a_derive_are_left_out() {
        assert_eq!(scan("struct A; #[allow(dead_code)] enum B {}").unwrap(), []);
    }

    #[test]
    fn helper_attributes_are_found_on_every_level() {
        let source = r#"
#[derive(Serialize, Default)]
#[serde(tag = "t")]
enum E {
    #[default]
    #[serde(rename = "a")]
    A,
    B { #[serde(default)] n: u8 },
    C(#[serde(skip)] u8),
}
"#;
        let ty = only(source);
        let found: Vec<_> = ty
            .helpers
            .iter()
            .map(|h| (h.kind, &source[h.span.clone()]))
            .collect();
        assert_eq!(
            found,
            [
                (Helper::Serde, r#"#[serde(tag = "t")]"#),
                (Helper::Default, "#[default]"),
                (Helper::Serde, r#"#[serde(rename = "a")]"#),
                (Helper::Serde, "#[serde(default)]"),
                (Helper::Serde, "#[serde(skip)]"),
            ]
        );
    }

    #[test]
    fn a_default_attribute_with_arguments_is_not_the_helper() {
        let ty = only("#[derive(Default)] struct A { #[default(1)] n: u8, #[default = 1] m: u8 }");
        assert_eq!(ty.helpers, []);
    }

    #[test]
    fn derives_in_macros_and_behind_cfg_attr_are_not_returned() {
        let types = scan(
            "macro_rules! m { () => { #[derive(Debug)] struct InDefinition; }; }
             make! { #[derive(Debug)] struct InCall; }
             #[cfg_attr(test, derive(Debug))] struct Conditional;",
        )
        .unwrap();
        assert_eq!(types, []);
    }

    #[test]
    fn a_file_that_does_not_parse_is_an_error() {
        let err = scan("struct A;\nstruct {").unwrap_err();
        assert_eq!(err.line, 2);
    }

    #[test]
    fn every_fixture_scans_and_holds_the_derives_of_its_answer() {
        for fixture in testutil::fixtures() {
            let mut found = std::collections::BTreeSet::new();
            for file in testutil::rust_files(&fixture) {
                let source = std::fs::read_to_string(&file).unwrap();
                let types = scan(&source).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
                let relative = testutil::slashes(file.strip_prefix(&fixture).unwrap());
                for ty in types {
                    for derived in ty.derive_attrs.iter().flat_map(|a| &a.traits) {
                        if let Some(handled) = derived.handled {
                            found.insert((
                                relative.clone(),
                                ty.name.clone(),
                                handled.name().to_owned(),
                            ));
                        }
                    }
                }
            }
            for expected in testutil::unused(&fixture) {
                assert!(
                    found.contains(&expected),
                    "{}: {expected:?} not found",
                    fixture.display()
                );
            }
        }
    }

    /// Prints every derive of the tree at `UNDERIVE_DUMP`, to compare with the prototype.
    #[test]
    #[ignore = "a development aid, run by hand"]
    fn dump() {
        let root = std::path::PathBuf::from(std::env::var("UNDERIVE_DUMP").unwrap());
        for file in testutil::rust_files(&root) {
            let Ok(source) = std::fs::read_to_string(&file) else {
                continue;
            };
            let Ok(types) = scan(&source) else {
                println!("! {}", file.display());
                continue;
            };
            for ty in types {
                for attr in &ty.derive_attrs {
                    for derived in &attr.traits {
                        let relative = file.strip_prefix(&root).unwrap().display();
                        let (line, name, path) = (attr.line, &ty.name, &derived.path);
                        println!("{relative} {line} {name} {path} {}", ty.helpers.len());
                    }
                }
            }
        }
    }

    #[test]
    fn the_not_candidates_fixture_has_one_derive() {
        let fixture = testutil::fixture("not-candidates");
        let source = std::fs::read_to_string(fixture.join("src/lib.rs")).unwrap();
        let ty = only(&source);
        assert_eq!(ty.name, "Conditional");
        assert_eq!(names(&ty.derive_attrs[0]), ["Clone"]);
    }
}
