//! Finds the derives in a source file and where they are written.
//!
//! Every position is a byte range in the source text, so that the edits can be made on the
//! text itself and leave the rest of the file exactly as it was (ADR-0004).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{AttrStyle, Attribute, Fields, Meta, Path, Token, Visibility};

use crate::platform::Predicate;

/// A trait whose derive cargo-underive handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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

impl Trait {
    /// The trait has a method that takes `self`. On a type that derefs to another, a call
    /// of it goes to the other type once the derive is gone (ADR-0014).
    pub fn has_a_method(self) -> bool {
        !matches!(
            self,
            Trait::Copy | Trait::Eq | Trait::Default | Trait::Deserialize
        )
    }
}

/// The kinds of helper attribute that are removed with their derive.
#[derive(Debug, Clone, Copy, PartialEq)]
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
#[derive(Debug, PartialEq)]
pub struct TypeDecl {
    pub name: String,
    /// Written with plain `pub`. `pub(crate)` and the like are not public (ADR-0003).
    pub public: bool,
    /// The strongest condition on the type or on something it is written inside.
    pub condition: Condition,
    pub derive_attrs: Vec<DeriveAttr>,
    /// On the type, its fields, its variants and their fields.
    pub helpers: Vec<HelperAttr>,
    /// It has a `#[serde(...)]` attribute, and a derive or an attribute macro that is not
    /// handled and may read it as well (ADR-0014).
    pub shares_serde: bool,
}

/// One `#[derive(...)]` attribute.
#[derive(Debug, PartialEq)]
pub struct DeriveAttr {
    /// From `#` to `]`.
    pub span: Range<usize>,
    /// The line of the `#`, starting at 1.
    pub line: usize,
    pub traits: Vec<DerivedTrait>,
}

/// One trait named in a derive attribute.
#[derive(Debug, PartialEq)]
pub struct DerivedTrait {
    /// As written, without whitespace: `Clone` or `serde::Serialize`.
    pub path: String,
    /// `None` when the trait is out of scope. Such a derive is never touched.
    pub handled: Option<Trait>,
    /// A keep comment on the attribute asks for this derive to stay (ADR-0009).
    pub kept: bool,
    pub span: Range<usize>,
}

#[derive(Debug, PartialEq)]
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

/// What a source file holds.
pub struct Scanned {
    /// The types that have a derive attribute, in source order.
    pub types: Vec<TypeDecl>,
    /// The keep comments that do nothing as they are written, each with its line and the
    /// reason, in the order of the lines.
    pub stray: Vec<(usize, String)>,
    /// Each condition that asks something of the platform and leaves code out where it
    /// is false, with its line and as it is written (ADR-0012): a `#[cfg(...)]`, a
    /// `#[cfg_attr(..., path = "...")]` and a branch of `cfg_if!` or `cfg_select!`. One
    /// that another macro writes is not seen.
    pub platform_cfgs: Vec<(usize, String, Predicate)>,
    /// Each type that has a type parameter with a default, as in `struct Plan<S = Step>`,
    /// with the names of the types in its defaults. An error shows `Plan<Step>` as `Plan`.
    pub defaults: Vec<(String, Vec<String>)>,
    /// The names of the types that implement `Deref`, by an `impl` or by a derive with that
    /// name (ADR-0014).
    pub derefs: Vec<String>,
}

/// The types alone.
#[cfg(test)]
pub fn scan(source: &str) -> Result<Vec<TypeDecl>, ScanError> {
    scan_file(source).map(|scanned| scanned.types)
}

/// Returns the types in `source` that have a derive attribute, and what is wrong with its
/// keep comments.
///
/// A derive that is not written directly on a type is not returned: one inside a macro
/// definition or a macro call, and one behind `cfg_attr`.
///
/// A keep comment is `// underive: keep`, for every derive of an attribute, or
/// `// underive: keep Debug, Clone`, for the ones it names. It is on the line above the
/// attribute, with nothing but other `//` comments between them, or at the end of the
/// attribute's last line (ADR-0009).
pub fn scan_file(source: &str) -> Result<Scanned, ScanError> {
    let file = syn::parse_file(source).map_err(|e| ScanError {
        line: e.span().start().line,
        message: e.to_string(),
    })?;
    let mut comments = BTreeMap::new();
    let mut stray = Vec::new();
    // A line of a string that reads like a keep comment is not one.
    let mut in_literals = None;
    for (index, line) in source.lines().enumerate() {
        if let Some(comment) = plain_comment(line.trim_start()) {
            let mut asked = keep_comment(comment);
            if asked.is_some()
                && in_literals
                    .get_or_insert_with(|| lines_in_literals(source))
                    .contains(&(index + 1))
            {
                asked = None;
            }
            if let Some(Err(why)) = &asked {
                stray.push((index + 1, why.clone()));
            }
            comments.insert(index + 1, asked.and_then(Result::ok));
        }
    }
    let mut collector = Collector {
        offsets: Offsets::new(source),
        types: Vec::new(),
        conditions: vec![Condition::of(&file.attrs)],
        comments,
        stray,
        platform_cfgs: Vec::new(),
        defaults: Vec::new(),
        derefs: Vec::new(),
    };
    collector.visit_file(&file);
    for (line, asked) in &collector.comments {
        if asked.is_some() {
            let why = "this keep comment is not on a derive attribute; write it on the line \
                       above `#[derive(...)]` or at the end of that line";
            collector.stray.push((*line, why.to_owned()));
        }
    }
    collector.stray.sort();
    Ok(Scanned {
        types: collector.types,
        stray: collector.stray,
        platform_cfgs: collector.platform_cfgs,
        defaults: collector.defaults,
        derefs: collector.derefs,
    })
}

/// The name of the type whose `impl` block holds `line`, the innermost one when impls are
/// nested. The lines are counted from 1.
pub fn impl_type_at(source: &str, line: usize) -> Option<String> {
    struct Finder {
        line: usize,
        /// The first line and the type of the innermost impl so far.
        found: Option<(usize, String)>,
    }
    impl<'ast> Visit<'ast> for Finder {
        fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
            let first = item.impl_token.span.start().line;
            let last = item.brace_token.span.close().end().line;
            let inner = self.found.as_ref().is_none_or(|(line, _)| first >= *line);
            if (first..=last).contains(&self.line)
                && inner
                && let syn::Type::Path(path) = &*item.self_ty
                && let Some(name) = path.path.segments.last()
            {
                self.found = Some((first, name.ident.to_string()));
            }
            visit::visit_item_impl(self, item);
        }
    }
    let file = syn::parse_file(source).ok()?;
    let mut finder = Finder { line, found: None };
    finder.visit_file(&file);
    finder.found.map(|(_, name)| name)
}

/// The name of the type that has a derive attribute on `line`. The lines are counted
/// from 1.
pub fn derive_type_at(source: &str, line: usize) -> Option<String> {
    let scanned = scan_file(source).ok()?;
    let on_the_line = |attr: &DeriveAttr| {
        let last = source[..attr.span.end].matches('\n').count() + 1;
        (attr.line..=last).contains(&line)
    };
    scanned
        .types
        .into_iter()
        .find(|decl| decl.derive_attrs.iter().any(on_the_line))
        .map(|decl| decl.name)
}

/// The lines that start inside a literal, such as the second line of a string.
fn lines_in_literals(source: &str) -> BTreeSet<usize> {
    fn walk(tokens: proc_macro2::TokenStream, lines: &mut BTreeSet<usize>) {
        for token in tokens {
            match token {
                proc_macro2::TokenTree::Group(group) => walk(group.stream(), lines),
                proc_macro2::TokenTree::Literal(literal) => {
                    let span = literal.span();
                    lines.extend(span.start().line + 1..=span.end().line);
                }
                _ => {}
            }
        }
    }
    let mut lines = BTreeSet::new();
    if let Ok(tokens) = source.parse::<proc_macro2::TokenStream>() {
        walk(tokens, &mut lines);
    }
    lines
}

/// The text of a `//` comment that is not a doc comment, given from its first character.
fn plain_comment(text: &str) -> Option<&str> {
    let comment = text.strip_prefix("//")?;
    (!comment.starts_with('/') && !comment.starts_with('!')).then_some(comment)
}

/// The names a keep comment gives, none for every derive of its attribute. `None` when the
/// comment is not addressed to cargo-underive, and an error when it is and asks for
/// something else than `keep`.
fn keep_comment(comment: &str) -> Option<Result<Vec<String>, String>> {
    let asked = comment.trim().strip_prefix("underive:")?.trim();
    let names = asked
        .strip_prefix("keep")
        .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    Some(match names {
        Some(names) => Ok(names
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect()),
        None => Err(format!(
            "`underive: {asked}` is not understood; write `underive: keep` or \
             `underive: keep Debug, Clone`"
        )),
    })
}

struct Collector<'s> {
    offsets: Offsets<'s>,
    types: Vec<TypeDecl>,
    /// The conditions of the file and of the items around the current one.
    conditions: Vec<Condition>,
    /// The lines that are a `//` comment and nothing else, each with the names it gives
    /// when it is a keep comment that no derive attribute has taken yet.
    comments: BTreeMap<usize, Option<Vec<String>>>,
    stray: Vec<(usize, String)>,
    platform_cfgs: Vec<(usize, String, Predicate)>,
    defaults: Vec<(String, Vec<String>)>,
    derefs: Vec<String>,
}

/// Whether this attribute of a type can belong to a macro that reads the other attributes
/// of the type, `#[serde(...)]` among them: a derive that is not handled, as
/// `#[derive(TS)]`, or an attribute that the language does not define, as `#[typeshare]`.
/// What is behind `cfg_attr` counts as if the condition held.
fn may_read_attributes(meta: &Meta) -> bool {
    const OF_THE_LANGUAGE: [&str; 16] = [
        "allow",
        "automatically_derived",
        "cfg",
        "clippy",
        "default",
        "deny",
        "deprecated",
        "diagnostic",
        "doc",
        "expect",
        "forbid",
        "must_use",
        "non_exhaustive",
        "repr",
        "rustfmt",
        "warn",
    ];
    let path = meta.path();
    if path.is_ident("derive") {
        let derives = meta
            .require_list()
            .and_then(|list| list.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated));
        return derives.map_or(true, |derives| {
            derives.iter().any(|path| Trait::from_path(path).is_none())
        });
    }
    if path.is_ident("cfg_attr") {
        let parts = meta
            .require_list()
            .and_then(|list| list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated));
        return parts.map_or(true, |parts| parts.iter().skip(1).any(may_read_attributes));
    }
    path.segments.first().is_none_or(|first| {
        first.ident != "serde" && OF_THE_LANGUAGE.iter().all(|name| first.ident != name)
    })
}

/// The attributes of an expression.
fn attrs_of(expr: &syn::Expr) -> &[Attribute] {
    macro_rules! attrs {
        ($($kind:ident)*) => {
            match expr {
                $(syn::Expr::$kind(expr) => &expr.attrs,)*
                _ => &[],
            }
        };
    }
    attrs!(
        Array Assign Async Await Binary Block Break Call Cast Closure Const Continue Field
        ForLoop Group If Index Infer Let Lit Loop Macro Match MethodCall Paren Path Range
        RawAddr Reference Repeat Return Struct Try TryBlock Tuple Unary Unsafe While Yield
    )
}

/// The names of the types in a type, as `Vec` and `Step` in `Vec<Step>`.
fn names_in(ty: &syn::Type) -> Vec<String> {
    struct Names(Vec<String>);
    impl<'ast> Visit<'ast> for Names {
        fn visit_path(&mut self, path: &'ast Path) {
            if let Some(last) = path.segments.last() {
                self.0.push(last.ident.to_string());
            }
            visit::visit_path(self, path);
        }
    }
    let mut names = Names(Vec::new());
    names.visit_type(ty);
    names.0
}

/// Reads what is inside `cfg(...)`.
fn predicate(meta: &Meta) -> Predicate {
    let parts = |list: &syn::MetaList| -> Option<Vec<Predicate>> {
        let parts = list
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .ok()?;
        Some(parts.iter().map(predicate).collect())
    };
    match meta {
        Meta::Path(path) => match path.get_ident() {
            Some(name) => Predicate::Flag(name.to_string()),
            None => Predicate::Other,
        },
        Meta::NameValue(pair) => match (pair.path.get_ident(), &pair.value) {
            (
                Some(name),
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(value),
                    ..
                }),
            ) => Predicate::Pair(name.to_string(), value.value()),
            _ => Predicate::Other,
        },
        Meta::List(list) if list.path.is_ident("all") => {
            parts(list).map_or(Predicate::Other, Predicate::All)
        }
        Meta::List(list) if list.path.is_ident("any") => {
            parts(list).map_or(Predicate::Other, Predicate::Any)
        }
        Meta::List(list) if list.path.is_ident("not") => match parts(list).as_deref() {
            Some([part]) => Predicate::Not(Box::new(part.clone())),
            _ => Predicate::Other,
        },
        Meta::List(_) => Predicate::Other,
    }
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
        let mut traits = derive_attrs.iter().flat_map(|attr| &attr.traits);
        if traits.any(|derived| derived.path.rsplit("::").next() == Some("Deref")) {
            self.derefs.push(name.to_string());
        }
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
        let shares_serde = helpers.iter().any(|helper| helper.kind == Helper::Serde)
            && attrs.iter().any(|attr| may_read_attributes(&attr.meta));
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
            shares_serde,
        });
    }

    fn derive_attr(&mut self, attr: &Attribute) -> Option<DeriveAttr> {
        if !matches!(attr.style, AttrStyle::Outer) || !attr.path().is_ident("derive") {
            return None;
        }
        let paths = attr
            .parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)
            .ok()?;
        let span = self.attr_span(attr);
        let line = attr.pound_token.span.start().line;
        let mut traits: Vec<DerivedTrait> = paths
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
                    kept: false,
                    span: self.offsets.between(start, last.ident.span()),
                }
            })
            .collect();
        for (at, names) in self.keep_comments(&span, line) {
            if names.is_empty() {
                traits.iter_mut().for_each(|derived| derived.kept = true);
            }
            for name in names {
                // `Serialize` is also the name of `serde::Serialize`.
                let named = |derived: &&mut DerivedTrait| {
                    derived.path == name || derived.path.rsplit("::").next() == Some(&name)
                };
                let mut found = false;
                for derived in traits.iter_mut().filter(named) {
                    derived.kept = true;
                    found = true;
                }
                if !found {
                    let why = format!(
                        "the keep comment names `{name}`, which this attribute does not derive"
                    );
                    self.stray.push((at, why));
                }
            }
        }
        Some(DeriveAttr { span, line, traits })
    }

    /// The keep comments on the derive attribute that starts on `line`, each with its line
    /// and the names it gives.
    fn keep_comments(&mut self, span: &Range<usize>, line: usize) -> Vec<(usize, Vec<String>)> {
        let mut found = Vec::new();
        let mut above = line - 1;
        while let Some(asked) = self.comments.get_mut(&above) {
            if let Some(names) = asked.take() {
                found.push((above, names));
            }
            above -= 1;
        }
        let source = self.offsets.source;
        let after = source[span.end..].lines().next().unwrap_or("");
        let last_line = source[..span.end].matches('\n').count() + 1;
        match plain_comment(after.trim_start()).and_then(keep_comment) {
            Some(Ok(names)) => found.push((last_line, names)),
            Some(Err(why)) => self.stray.push((last_line, why)),
            None => {}
        }
        found
    }

    /// Visits what is inside something with these attributes.
    fn under(&mut self, attrs: &[Attribute], visit: impl FnOnce(&mut Self)) {
        self.conditions.push(Condition::of(attrs));
        visit(self);
        self.conditions.pop();
    }

    /// Notes the defaults of the type parameters of a type.
    fn add_defaults(&mut self, name: &syn::Ident, generics: &syn::Generics) {
        let defaults: Vec<String> = generics
            .type_params()
            .filter_map(|param| param.default.as_ref())
            .flat_map(|(_, default)| names_in(default))
            .collect();
        if !defaults.is_empty() {
            self.defaults.push((name.to_string(), defaults));
        }
    }

    fn attr_span(&self, attr: &Attribute) -> Range<usize> {
        self.offsets
            .between(attr.pound_token.span, attr.bracket_token.span.close())
    }
}

fn field_attrs(fields: &Fields) -> impl Iterator<Item = &[Attribute]> {
    fields.iter().map(|f| f.attrs.as_slice())
}

/// A later branch is compiled where none of the conditions before it holds.
fn none_of(before: &[Predicate]) -> Vec<Predicate> {
    let not = |condition: &Predicate| Predicate::Not(Box::new(condition.clone()));
    before.iter().map(not).collect()
}

/// The conditions on the platform in a file (ADR-0012).
struct PlatformCfgs<'a, 's> {
    offsets: &'a Offsets<'s>,
    found: &'a mut Vec<(usize, String, Predicate)>,
}

/// How the `else` of a `cfg_if!` is shown, which has no condition of its own.
pub const CFG_IF_ELSE: &str = "the `else` of a `cfg_if!`";

impl PlatformCfgs<'_, '_> {
    fn add(&mut self, line: usize, written: String, predicate: Predicate) {
        if predicate.names_a_platform() {
            self.found.push((line, written, predicate));
        }
    }

    /// `#[cfg(windows)]`, and `#[cfg_attr(windows, path = "windows.rs")]`, which names the
    /// file of a module. Any other `cfg_attr` leaves no code out.
    fn attribute(&mut self, attr: &Attribute) {
        let condition = if attr.path().is_ident("cfg") {
            attr.parse_args::<Meta>().ok()
        } else if attr.path().is_ident("cfg_attr") {
            attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
                .ok()
                .filter(|parts| {
                    parts
                        .iter()
                        .skip(1)
                        .any(|part| part.path().is_ident("path"))
                })
                .and_then(|parts| parts.into_iter().next())
        } else {
            None
        };
        if let Some(condition) = condition {
            let span = self
                .offsets
                .between(attr.pound_token.span, attr.bracket_token.span.close());
            let written = self.offsets.source[span].to_owned();
            let line = attr.pound_token.span.start().line;
            self.add(line, written, predicate(&condition));
        }
    }

    /// The branches of `cfg_if! { if #[cfg(a)] { ... } else if #[cfg(b)] { ... } else { ... } }`.
    /// A branch is compiled where its condition holds and none before it does.
    fn cfg_if(&mut self, mac: &syn::Macro) {
        use proc_macro2::{Delimiter, TokenTree};
        if mac.path.segments.last().is_none_or(|s| s.ident != "cfg_if") {
            return;
        }
        let mut tokens = mac.tokens.clone().into_iter().peekable();
        let mut before: Vec<Predicate> = Vec::new();
        loop {
            let (Some(TokenTree::Ident(word)), Some(TokenTree::Punct(pound))) =
                (tokens.next(), tokens.next())
            else {
                return;
            };
            let (Some(TokenTree::Group(attr)), Some(TokenTree::Group(block))) =
                (tokens.next(), tokens.next())
            else {
                return;
            };
            if word != "if" || pound.as_char() != '#' || attr.delimiter() != Delimiter::Bracket {
                return;
            }
            let Ok(Meta::List(cfg)) = syn::parse2::<Meta>(attr.stream()) else {
                return;
            };
            let Ok(condition) = cfg.parse_args::<Meta>() else {
                return;
            };
            if !cfg.path.is_ident("cfg") {
                return;
            }
            let condition = predicate(&condition);
            let mut branch = none_of(&before);
            branch.push(condition.clone());
            let span = self.offsets.between(pound.span(), attr.span_close());
            let written = self.offsets.source[span].to_owned();
            self.add(pound.span().start().line, written, Predicate::All(branch));
            self.inside(block.stream());
            before.push(condition);

            let Some(TokenTree::Ident(word)) = tokens.next() else {
                return;
            };
            if word != "else" {
                return;
            }
            if let Some(TokenTree::Group(block)) = tokens.peek() {
                let line = word.span().start().line;
                self.add(
                    line,
                    CFG_IF_ELSE.to_owned(),
                    Predicate::All(none_of(&before)),
                );
                self.inside(block.stream());
                return;
            }
        }
    }

    /// The arms of `cfg_select! { unix => { ... } windows => 2, _ => { ... } }`, which the
    /// standard library has in place of `cfg_if!`. An arm is compiled where its condition
    /// holds and none before it does, and `_` is what is left.
    fn cfg_select(&mut self, mac: &syn::Macro) {
        use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};
        if mac
            .path
            .segments
            .last()
            .is_none_or(|s| s.ident != "cfg_select")
        {
            return;
        }
        let is = |token: Option<&TokenTree>, c: char| matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == c);
        let mut tokens = mac.tokens.clone().into_iter().peekable();
        let mut before: Vec<Predicate> = Vec::new();
        while tokens.peek().is_some() {
            // The condition is what stands before `=>`.
            let mut condition = TokenStream::new();
            let mut ends: Option<(Span, Span)> = None;
            loop {
                match tokens.next() {
                    None => return,
                    Some(TokenTree::Punct(punct))
                        if punct.as_char() == '='
                            && punct.spacing() == Spacing::Joint
                            && is(tokens.peek(), '>') =>
                    {
                        tokens.next();
                        break;
                    }
                    Some(token) => {
                        let first = ends.map_or(token.span(), |(first, _)| first);
                        ends = Some((first, token.span()));
                        condition.extend([token]);
                    }
                }
            }
            let Some((first, last)) = ends else {
                return;
            };
            let written = &self.offsets.source[self.offsets.between(first, last)];
            let own = (written != "_").then(|| {
                syn::parse2::<Meta>(condition).map_or(Predicate::Other, |meta| predicate(&meta))
            });
            let mut arm = none_of(&before);
            arm.extend(own.clone());
            let written = format!("cfg_select! {{ {written} => ... }}");
            self.add(first.start().line, written, Predicate::All(arm));
            // The arm is a block, or an expression that ends with a comma.
            match tokens.next() {
                Some(TokenTree::Group(block)) if block.delimiter() == Delimiter::Brace => {
                    self.inside(block.stream());
                    if is(tokens.peek(), ',') {
                        tokens.next();
                    }
                }
                Some(token) => {
                    let mut token = Some(token);
                    while token.is_some() && !is(token.as_ref(), ',') {
                        token = tokens.next();
                    }
                }
                None => return,
            }
            match own {
                Some(own) => before.push(own),
                None => return,
            }
        }
    }

    /// What a branch of `cfg_if!` holds: items or statements, with conditions of their own.
    fn inside(&mut self, branch: proc_macro2::TokenStream) {
        use syn::parse::Parser;
        if let Ok(statements) = syn::Block::parse_within.parse2(branch) {
            for statement in &statements {
                self.visit_stmt(statement);
            }
        }
    }
}

impl<'ast> Visit<'ast> for PlatformCfgs<'_, '_> {
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        self.attribute(attr);
        visit::visit_attribute(self, attr);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.cfg_if(mac);
        self.cfg_select(mac);
        visit::visit_macro(self, mac);
    }
}

impl<'ast> Visit<'ast> for Collector<'_> {
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        let mut cfgs = PlatformCfgs {
            offsets: &self.offsets,
            found: &mut self.platform_cfgs,
        };
        cfgs.attribute(attr);
        visit::visit_attribute(self, attr);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let mut cfgs = PlatformCfgs {
            offsets: &self.offsets,
            found: &mut self.platform_cfgs,
        };
        cfgs.cfg_if(mac);
        cfgs.cfg_select(mac);
        visit::visit_macro(self, mac);
    }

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
        self.under(attrs, |this| visit::visit_item(this, item));
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let of_deref = |path: &Path| path.segments.last().is_some_and(|s| s.ident == "Deref");
        if item.trait_.as_ref().is_some_and(|(path, _)| of_deref(path))
            && let syn::Type::Path(path) = &*item.self_ty
            && let Some(name) = path.path.segments.last()
        {
            self.derefs.push(name.ident.to_string());
        }
        visit::visit_item_impl(self, item);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.under(&item.attrs, |this| visit::visit_impl_item_fn(this, item));
    }

    fn visit_impl_item_const(&mut self, item: &'ast syn::ImplItemConst) {
        self.under(&item.attrs, |this| visit::visit_impl_item_const(this, item));
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        self.under(&item.attrs, |this| visit::visit_trait_item_fn(this, item));
    }

    fn visit_trait_item_const(&mut self, item: &'ast syn::TraitItemConst) {
        self.under(&item.attrs, |this| {
            visit::visit_trait_item_const(this, item)
        });
    }

    // A type can be declared inside a function, under a condition on a statement or on a
    // part of an expression: `#[cfg(windows)] { ... }`.

    fn visit_local(&mut self, local: &'ast syn::Local) {
        self.under(&local.attrs, |this| visit::visit_local(this, local));
    }

    fn visit_expr(&mut self, expr: &'ast syn::Expr) {
        self.under(attrs_of(expr), |this| visit::visit_expr(this, expr));
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.under(&arm.attrs, |this| visit::visit_arm(this, arm));
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        self.under(&field.attrs, |this| visit::visit_field_value(this, field));
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        let inner: Vec<&[Attribute]> = field_attrs(&item.fields).collect();
        self.add_defaults(&item.ident, &item.generics);
        self.add(&item.ident, &item.vis, &item.attrs, &inner);
        visit::visit_item_struct(self, item);
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        let mut inner: Vec<&[Attribute]> = Vec::new();
        for variant in &item.variants {
            inner.push(&variant.attrs);
            inner.extend(field_attrs(&variant.fields));
        }
        self.add_defaults(&item.ident, &item.generics);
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
        self.add_defaults(&item.ident, &item.generics);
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

    #[test]
    fn a_condition_inside_a_function_counts() {
        use Condition::{Always, Other};
        let types = scan(
            "fn f() {
                #[cfg(windows)] { #[derive(Clone)] struct Block; }
                #[cfg(windows)] let x = { #[derive(Clone)] struct Let; 1 };
                #[cfg(windows)] if true { #[derive(Clone)] struct If; }
                match 1 {
                    #[cfg(windows)] 1 => { #[derive(Clone)] struct Arm; }
                    _ => { #[derive(Clone)] struct OtherArm; }
                }
                S { #[cfg(windows)] a: { #[derive(Clone)] struct Field; 1 } };
                { #[derive(Clone)] struct Plain; }
            }
            impl T { #[cfg(windows)] const A: u8 = { #[derive(Clone)] struct Const; 1 }; }",
        )
        .unwrap();
        let conditions: Vec<(&str, Condition)> = types
            .iter()
            .map(|ty| (ty.name.as_str(), ty.condition))
            .collect();
        assert_eq!(
            conditions,
            [
                ("Block", Other),
                ("Let", Other),
                ("If", Other),
                ("Arm", Other),
                ("OtherArm", Always),
                ("Field", Other),
                ("Plain", Always),
                ("Const", Other),
            ]
        );
    }

    #[test]
    fn the_types_that_deref_are_named() {
        let scanned = scan_file(
            "impl Deref for A { } impl<T: X> std::ops::Deref for b::B<T> { }
             #[derive(derive_more::Deref)] struct C(u8);
             impl DerefMut for D { } impl E { }",
        )
        .unwrap();
        assert_eq!(scanned.derefs, ["A", "B", "C"]);
    }

    #[test]
    fn a_serde_attribute_is_shared_with_what_may_read_it() {
        let shares = |attrs: &str| {
            let source = format!("{attrs} #[serde(rename = \"b\")] struct A;");
            scan(&source).unwrap()[0].shares_serde
        };
        for shared in [
            "#[derive(Serialize, TS)]",
            "#[derive(Serialize)] #[derive(schemars::JsonSchema)]",
            "#[derive(Serialize)] #[cfg_attr(feature = \"ts\", derive(TS))]",
            "#[typeshare] #[derive(Serialize)]",
            "#[derive(Serialize)] #[cfg_attr(feature = \"ts\", typeshare::typeshare)]",
        ] {
            assert!(shares(shared), "{shared}");
        }
        for alone in [
            "#[derive(Serialize, Debug, std::hash::Hash)]",
            "/// Docs.\n#[derive(Serialize)] #[allow(dead_code)] #[repr(C)]",
            "#[derive(Serialize)] #[cfg_attr(test, derive(Debug), allow(unused))]",
            "#[derive(Serialize)] #[rustfmt::skip]",
        ] {
            assert!(!shares(alone), "{alone}");
        }
        let without = scan("#[derive(Serialize, TS)] struct A;").unwrap();
        assert!(!without[0].shares_serde, "there is no attribute to lose");
    }
    use crate::testutil;

    fn only(source: &str) -> TypeDecl {
        let mut types = scan(source).unwrap();
        assert_eq!(types.len(), 1, "{types:#?}");
        types.remove(0)
    }

    fn names(attr: &DeriveAttr) -> Vec<&str> {
        attr.traits.iter().map(|t| t.path.as_str()).collect()
    }

    /// The derives of the one type in `source` that a keep comment asks to stay, and what
    /// is wrong with the keep comments.
    fn kept(source: &str) -> (Vec<String>, Vec<(usize, String)>) {
        let scanned = scan_file(source).unwrap();
        assert_eq!(scanned.types.len(), 1, "{:#?}", scanned.types);
        let attrs = scanned.types[0].derive_attrs.iter();
        let kept = attrs
            .flat_map(|attr| &attr.traits)
            .filter(|derived| derived.kept)
            .map(|derived| derived.path.clone())
            .collect();
        (kept, scanned.stray)
    }

    #[test]
    fn a_keep_comment_above_the_attribute_keeps_its_derives() {
        let all = "// underive: keep\n#[derive(Debug, Clone)]\nstruct A;\n";
        assert_eq!(kept(all), (vec!["Debug".into(), "Clone".into()], vec![]));
        let named = "//underive:keep Clone,  serde::Serialize\n\
                     #[derive(Debug, Clone, serde::Serialize)]\nstruct A;\n";
        assert_eq!(kept(named).0, ["Clone", "serde::Serialize"]);
        // `Serialize` is the last segment of the path that is written.
        let by_name = "    // underive: keep Serialize Debug\n    \
                       #[derive(Debug, Clone, serde::Serialize)]\n    struct A;\n";
        assert_eq!(
            kept(by_name),
            (vec!["Debug".into(), "serde::Serialize".into()], vec![])
        );
        // Other comments can stand between the two, and nothing else.
        let below = "// underive: keep Debug\n// Printed by hand in a debugger.\n\
                     #[derive(Debug, Clone)]\nstruct A;\n";
        assert_eq!(kept(below), (vec!["Debug".into()], vec![]));
        let apart = "// underive: keep Debug\n/// A.\n#[derive(Debug, Clone)]\nstruct A;\n";
        let (kept_apart, stray) = kept(apart);
        assert!(kept_apart.is_empty());
        assert_eq!(stray.len(), 1);
        assert_eq!(stray[0].0, 1);
        assert!(
            stray[0].1.contains("not on a derive attribute"),
            "{stray:?}"
        );
    }

    #[test]
    fn a_keep_comment_at_the_end_of_the_attribute_keeps_its_derives() {
        let one_line = "#[derive(Debug, Clone)] // underive: keep Clone\nstruct A;\n";
        assert_eq!(kept(one_line), (vec!["Clone".into()], vec![]));
        let many_lines = "#[derive(\n    Debug,\n    Clone,\n)] // underive: keep\nstruct A;\n";
        assert_eq!(kept(many_lines).0, ["Debug", "Clone"]);
        // Each attribute has its own.
        let two = "// underive: keep\n#[derive(Debug)]\n#[derive(Clone)]\nstruct A;\n";
        assert_eq!(kept(two), (vec!["Debug".into()], vec![]));
    }

    #[test]
    fn a_keep_comment_that_does_nothing_is_told() {
        let source = "\
// underive: keep Debgu, Clone
#[derive(Debug, Clone)] // underive: kep
struct A;

// underive: keep
/// underive: keep is for a derive.
// Run cargo underive: keep the output.
fn f() {}
";
        let (kept, stray) = kept(source);
        assert_eq!(kept, ["Clone"]);
        let lines: Vec<usize> = stray.iter().map(|(line, _)| *line).collect();
        assert_eq!(lines, [1, 2, 5]);
        assert!(stray[0].1.contains("names `Debgu`"), "{stray:?}");
        assert!(
            stray[1].1.contains("`underive: kep` is not understood"),
            "{stray:?}"
        );
        assert!(
            stray[2].1.contains("not on a derive attribute"),
            "{stray:?}"
        );
    }

    #[test]
    fn a_cfg_on_the_platform_is_found_wherever_it_is_written() {
        let source = "\
#![cfg(not(target_arch = \"wasm32\"))]
#[cfg(windows)]
mod win;
#[cfg(feature = \"std\")]
fn with_std() {}
#[cfg(test)]
mod tests {}
struct A {
    #[cfg(all(unix, feature = \"std\"))]
    fd: i32,
}
fn f() {
    #[cfg(target_os = \"linux\")]
    let x = 1;
    match 1 {
        #[cfg(any(windows, target_os = \"macos\"))]
        1 => {}
        _ => {}
    }
}
macro_rules! m {
    () => {
        #[cfg(windows)]
        fn hidden() {}
    };
}
";
        let scanned = scan_file(source).unwrap();
        let found: Vec<(usize, &str)> = scanned
            .platform_cfgs
            .iter()
            .map(|(line, written, _)| (*line, written.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (1, "#![cfg(not(target_arch = \"wasm32\"))]"),
                (2, "#[cfg(windows)]"),
                (9, "#[cfg(all(unix, feature = \"std\"))]"),
                (13, "#[cfg(target_os = \"linux\")]"),
                (16, "#[cfg(any(windows, target_os = \"macos\"))]"),
            ]
        );
        assert_eq!(
            scanned.platform_cfgs[2].2,
            Predicate::All(vec![
                Predicate::Flag("unix".into()),
                Predicate::Pair("feature".into(), "std".into()),
            ])
        );
    }

    #[test]
    fn a_cfg_attr_leaves_code_out_only_when_it_names_a_file() {
        let source = "\
#[cfg_attr(windows, path = \"windows.rs\")]
#[cfg_attr(unix, path = \"unix.rs\")]
mod sys;
#[cfg_attr(windows, derive(Clone))]
#[cfg_attr(target_os = \"linux\", allow(dead_code))]
struct A;
#[cfg_attr(feature = \"std\", path = \"std.rs\")]
mod io;
";
        let scanned = scan_file(source).unwrap();
        let found: Vec<(usize, &str)> = scanned
            .platform_cfgs
            .iter()
            .map(|(line, written, _)| (*line, written.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (1, "#[cfg_attr(windows, path = \"windows.rs\")]"),
                (2, "#[cfg_attr(unix, path = \"unix.rs\")]"),
            ]
        );
        assert_eq!(
            scanned.platform_cfgs[0].2,
            Predicate::Flag("windows".into())
        );
    }

    #[test]
    fn the_branches_of_cfg_if_are_conditions_too() {
        let flag = |name: &str| Predicate::Flag(name.to_owned());
        let not = |condition: Predicate| Predicate::Not(Box::new(condition));
        let source = "\
cfg_if::cfg_if! {
    if #[cfg(unix)] {
        mod unix;
    } else if #[cfg(windows)] {
        #[cfg(target_arch = \"x86_64\")]
        mod windows;
    } else {
        mod other;
    }
}
fn f() {
    cfg_if! {
        if #[cfg(feature = \"std\")] {
            let x = 1;
        } else {
            let x = 2;
        }
    }
    cfg_if! { if #[cfg(target_os = \"linux\")] { let y = 1; } }
    other_macro! { if #[cfg(windows)] { } }
}
";
        let scanned = scan_file(source).unwrap();
        let found: Vec<(usize, &str)> = scanned
            .platform_cfgs
            .iter()
            .map(|(line, written, _)| (*line, written.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (2, "#[cfg(unix)]"),
                (4, "#[cfg(windows)]"),
                (5, "#[cfg(target_arch = \"x86_64\")]"),
                (7, CFG_IF_ELSE),
                (19, "#[cfg(target_os = \"linux\")]"),
            ]
        );
        let conditions: Vec<&Predicate> = scanned.platform_cfgs.iter().map(|c| &c.2).collect();
        assert_eq!(conditions[0], &Predicate::All(vec![flag("unix")]));
        // A later branch is compiled where none before it is.
        assert_eq!(
            conditions[1],
            &Predicate::All(vec![not(flag("unix")), flag("windows")])
        );
        assert_eq!(
            conditions[3],
            &Predicate::All(vec![not(flag("unix")), not(flag("windows"))])
        );
    }

    #[test]
    fn the_arms_of_cfg_select_are_conditions_too() {
        let flag = |name: &str| Predicate::Flag(name.to_owned());
        let not = |condition: Predicate| Predicate::Not(Box::new(condition));
        let source = "\
cfg_select! {
    unix => { mod unix; }
    all(windows, target_pointer_width = \"64\") => {
        #[cfg(target_env = \"msvc\")]
        mod win64;
    }
    _ => { mod other; }
}
fn f() -> u8 {
    let a = std::cfg_select! { target_os = \"linux\" => 1, windows => { 2 } _ => 3 };
    let b = cfg_select! { feature = \"std\" => 1, _ => 2 };
    a + b
}
";
        let scanned = scan_file(source).unwrap();
        let found: Vec<(usize, &str)> = scanned
            .platform_cfgs
            .iter()
            .map(|(line, written, _)| (*line, written.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (2, "cfg_select! { unix => ... }"),
                (
                    3,
                    "cfg_select! { all(windows, target_pointer_width = \"64\") => ... }"
                ),
                (4, "#[cfg(target_env = \"msvc\")]"),
                (7, "cfg_select! { _ => ... }"),
                (10, "cfg_select! { target_os = \"linux\" => ... }"),
                (10, "cfg_select! { windows => ... }"),
                (10, "cfg_select! { _ => ... }"),
            ]
        );
        let conditions: Vec<&Predicate> = scanned.platform_cfgs.iter().map(|c| &c.2).collect();
        assert_eq!(conditions[0], &Predicate::All(vec![flag("unix")]));
        let win64 = Predicate::All(vec![
            flag("windows"),
            Predicate::Pair("target_pointer_width".into(), "64".into()),
        ]);
        assert_eq!(
            conditions[3],
            &Predicate::All(vec![not(flag("unix")), not(win64)])
        );
        assert_eq!(
            conditions[5],
            &Predicate::All(vec![
                not(Predicate::Pair("target_os".into(), "linux".into())),
                flag("windows"),
            ])
        );
    }

    #[test]
    fn the_defaults_of_type_parameters_are_noted() {
        let source = "\
struct Plan<S = Step, const N: usize = 3> { steps: Vec<S> }
enum Tree<'a, K = u32, V = Vec<model::Leaf<'a>>> { Node(K, V), End(&'a str) }
#[derive(Clone)]
struct Plain<T> { inner: T }
struct None;
";
        let scanned = scan_file(source).unwrap();
        let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(
            scanned.defaults,
            [
                ("Plan".to_owned(), names(&["Step"])),
                ("Tree".to_owned(), names(&["u32", "Vec", "Leaf"])),
            ]
        );
    }

    #[test]
    fn the_impl_a_line_is_in_names_its_type() {
        let source = "\
struct A;
impl A {
    fn f(self) {}
}
impl std::fmt::Display for path::B<u8> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        struct Inner;
        impl Inner {
            fn g(self) {}
        }
        Ok(())
    }
}
fn free() {}
";
        assert_eq!(impl_type_at(source, 3).as_deref(), Some("A"));
        assert_eq!(impl_type_at(source, 6).as_deref(), Some("B"));
        assert_eq!(impl_type_at(source, 9).as_deref(), Some("Inner"));
        assert_eq!(impl_type_at(source, 11).as_deref(), Some("B"));
        assert_eq!(impl_type_at(source, 1), None);
        assert_eq!(impl_type_at(source, 14), None);
        assert_eq!(impl_type_at("not rust {", 1), None);
    }

    #[test]
    fn the_derive_attribute_on_a_line_names_its_type() {
        let source = "\
/// A.
#[derive(Debug)]
#[derive(
    Clone,
    PartialEq,
)]
struct A;
#[derive(Hash)] struct B;
";
        assert_eq!(derive_type_at(source, 2).as_deref(), Some("A"));
        assert_eq!(derive_type_at(source, 5).as_deref(), Some("A"));
        assert_eq!(derive_type_at(source, 6).as_deref(), Some("A"));
        assert_eq!(derive_type_at(source, 8).as_deref(), Some("B"));
        assert_eq!(derive_type_at(source, 1), None);
        assert_eq!(derive_type_at(source, 7), None);
    }

    #[test]
    fn a_line_of_a_string_is_not_a_keep_comment() {
        let source = "\
const TEXT: &str = \"
// underive: keep
#[derive(Debug)]
// underive: kep
\";
// underive: keep Clone
#[derive(Debug, Clone)]
struct A;
fn f() -> &'static str {
    r#\"
    // underive: keep
    \"#
}
";
        assert_eq!(kept(source), (vec!["Clone".into()], vec![]));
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
