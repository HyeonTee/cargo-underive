//! Reads a compiler error as "this type needs this trait" (ADR-0002).
//!
//! The compiler has no stable wording, so nothing here is trusted to be complete. An error
//! that is read wrongly or not at all only costs time: the search restores more than it had
//! to, or falls back to bisection. It never makes a used derive look unused, because a
//! derive is reported only once the workspace compiles without it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::check::Diagnostic;
use crate::scan::Trait;

/// A type that an error says must implement a trait.
#[derive(Debug, PartialEq)]
pub struct Need {
    /// A name from the error. It may be any identifier of a type expression, such as `Vec`
    /// in `Vec<Order>`: the caller keeps the names it knows.
    pub type_name: String,
    pub tr: Trait,
    /// The file that defines the type, when the error shows it. It tells types with the
    /// same name apart.
    pub defined_in: Option<PathBuf>,
}

/// The needs that the error states in a form this module knows.
pub fn attribute(diagnostic: &Diagnostic) -> Vec<Need> {
    let mut found: BTreeSet<(String, Trait)> = BTreeSet::new();
    let mut add = |type_expr: &str, trait_expr: &str| {
        if let Some(tr) = trait_in(trait_expr) {
            for name in identifiers(type_expr) {
                found.insert((name.to_owned(), tr));
            }
        }
    };

    let all = diagnostic.with_children();
    let mut texts: Vec<&str> = Vec::new();
    for d in &all {
        texts.push(&d.message);
        texts.extend(d.spans.iter().filter_map(|s| s.label.as_deref()));
    }

    for text in &texts {
        // consider annotating `Order` with `#[derive(Clone, Debug)]`
        for c in captures(text, &["annotating `", "` with `#[derive(", ")]`"]) {
            for tr in c[1].split(',') {
                add(c[0], tr);
            }
        }
        // `Order` doesn't implement `Debug`; `Top` does not implement `Clone`
        for middle in ["` doesn't implement `", "` does not implement `"] {
            for c in captures(text, &["`", middle, "`"]) {
                add(c[0], c[1]);
            }
        }
        // the trait `Eq` is not implemented for `Id`
        for c in captures(text, &["the trait `", "` is not implemented for `", "`"]) {
            add(c[1], c[0]);
        }
        // an implementation of `PartialEq` might be missing for `Pt`
        for c in captures(
            text,
            &["implementation of `", "` might be missing for `", "`"],
        ) {
            add(c[1], c[0]);
        }
        // move occurs because `p` has type `Pt`, which does not implement the `Copy` trait
        for c in captures(
            text,
            &["has type `", "`, which does not implement the `", "` trait"],
        ) {
            add(c[0], c[1]);
        }
        // A move error that offers a clone is about a value that used to be `Copy`.
        for c in captures(
            text,
            &["if `", "` implemented `Clone`, you could clone the value"],
        ) {
            add(c[0], "Copy");
        }
        // the trait bound `Id: Eq` is not satisfied; doesn't satisfy `Vec<Tag<'_>>: Clone`
        for quoted in quoted(text) {
            if let Some((type_expr, trait_expr)) = quoted.rsplit_once(": ") {
                add(type_expr, trait_expr);
            }
        }
    }

    // binary operation `==` cannot be applied to type `&Pt`; cannot compare `&Pt`
    //
    // The operator alone tells the trait. The notes that name it are not always there:
    // 1.103 leaves them out when the operands are references.
    for c in captures(&diagnostic.message, &["cannot compare `", "`"]) {
        add(c[0], "PartialEq");
    }
    for c in captures(
        &diagnostic.message,
        &["binary operation `", "` cannot be applied to type `", "`"],
    ) {
        match c[0] {
            "==" | "!=" => add(c[1], "PartialEq"),
            "<" | "<=" | ">" | ">=" => add(c[1], "PartialOrd"),
            _ => {}
        }
    }

    // no method named `clone` found for struct `Tick` in the current scope
    for c in captures(&diagnostic.message, &["named `", "` found for "]) {
        let item = c[0];
        let marker = "` found for ";
        let after = diagnostic
            .message
            .find(marker)
            .map_or("", |at| &diagnostic.message[at + marker.len()..]);
        let Some(type_expr) = quoted(after).into_iter().next() else {
            continue;
        };
        // The compiler lists the traits that define the item, when it knows them.
        let mut candidates = Vec::new();
        for text in &texts {
            for line in text.lines() {
                if let Some(c) = captures(line, &["candidate #", ": `", "`"]).first() {
                    candidates.push(c[1]);
                }
            }
        }
        if candidates.is_empty() {
            if let Some(tr) = trait_of_item(item) {
                add(type_expr, tr.name());
            }
        } else {
            for candidate in candidates {
                add(type_expr, candidate);
            }
        }
    }

    // the trait `Copy` cannot be implemented for this type
    //     leaf: Leaf   <- this field does not implement `Copy`
    for span in all.iter().flat_map(|d| &d.spans) {
        let label = span.label.as_deref().unwrap_or("");
        for c in captures(label, &["this field does not implement `", "`"]) {
            for text in &span.text {
                add(text.highlighted(), c[0]);
            }
        }
    }

    // expected `Config`, found `&Config`
    for name in cloned_references(diagnostic) {
        found.insert((name.to_owned(), Trait::Clone));
    }

    let mut needs = with_definitions(diagnostic, found);
    if diagnostic.level == "warning" {
        needs.extend(of_warning(diagnostic));
    }
    needs
}

/// The start of the note that the search adds to a new warning that is inside an `impl`
/// block: the type's name and a backquote follow.
pub const IN_AN_IMPL_OF: &str = "in an impl of `";

/// The start of the note that the search adds to a new warning that is on a derive
/// attribute: the name of the type that has the attribute and a backquote follow.
pub const ON_A_DERIVE_OF: &str = "on a derive of `";

/// The derives whose removal can leave a warning about dead code with this message.
///
/// ```text
/// field `name` is never read            a derive that read the field is gone
/// variant `Fast` is never constructed   a derive that built the variant is gone
/// ```
///
/// `Clone` and `Debug` are never among them, since the compiler does not count them as a
/// use, and neither are `Copy` and `Eq`, which have no code. `Ord` is left out as well: it
/// would bring `Eq` back with it, and `PartialOrd` answers for the fields it reads.
///
/// Any other message stands for all of them. For a struct that is never constructed, the
/// compilers do not agree on what counts as building it.
fn behind_dead_code(message: &str) -> Vec<Trait> {
    let reads = [
        Trait::PartialEq,
        Trait::PartialOrd,
        Trait::Hash,
        Trait::Serialize,
    ];
    let builds = [Trait::Default, Trait::Deserialize];
    let of_variants = message.starts_with("variant") || message.starts_with("multiple variants");
    if message.contains("never read") {
        reads.to_vec()
    } else if of_variants && message.contains("never constructed") {
        builds.to_vec()
    } else {
        reads.into_iter().chain(builds).collect()
    }
}

/// The needs of a warning that is about a type, and not about a use of it (ADR-0008).
/// Such a warning shows the type by where it is:
///
/// ```text
/// field `name` is never read                  on `Row`, labelled "field in this struct"
/// struct `Draft` is never constructed
/// type does not implement `Debug`; consider   on `pub struct Shown {`
/// ```
///
/// The trait is the one the warning names. A warning about dead code names none: a derive
/// that read the field or built the type is gone ([`behind_dead_code`]).
fn of_warning(diagnostic: &Diagnostic) -> Vec<Need> {
    // The lints of clippy that are about one derive (ADR-0010). The first two do not name
    // the type, which is then the one the search has added in a note.
    let primary = diagnostic.spans.iter().find(|span| span.is_primary);
    let noted = |start: &str, tr: Trait, defined_in: Option<PathBuf>| -> Vec<Need> {
        let notes = diagnostic.children.iter();
        notes
            .flat_map(|note| captures(&note.message, &[start, "`"]))
            .map(|c| Need {
                type_name: c[0].to_owned(),
                tr,
                defined_in: defined_in.clone(),
            })
            .collect()
    };
    match diagnostic.code() {
        // `to_*`, `as_*` and the like may take `self` by value when the type is `Copy`.
        Some("clippy::wrong_self_convention") => {
            return noted(IN_AN_IMPL_OF, Trait::Copy, None);
        }
        // `PartialEq` is derived and `Eq` could be: the span is on the derive.
        Some("clippy::derive_partial_eq_without_eq") => {
            let file = primary.map(|span| span.file_name.clone());
            return noted(ON_A_DERIVE_OF, Trait::Eq, file);
        }
        // An argument that is not consumed may be passed by value when its type is
        // `Copy`: the span is on the type of the argument.
        Some("clippy::needless_pass_by_value") => {
            let texts = primary.into_iter().flat_map(|span| &span.text);
            return texts
                .flat_map(|text| identifiers(text.highlighted()))
                .map(|name| Need {
                    type_name: name.to_owned(),
                    tr: Trait::Copy,
                    defined_in: None,
                })
                .collect();
        }
        _ => {}
    }
    let dead_code = diagnostic.code() == Some("dead_code");
    let mut types: BTreeSet<(String, Option<PathBuf>)> = BTreeSet::new();
    for span in &diagnostic.spans {
        let file = Some(span.file_name.clone());
        let label = span.label.as_deref().unwrap_or("");
        let on_the_name = ["in this struct", "in this enum", "in this union"]
            .iter()
            .any(|end| label.ends_with(end));
        for text in &span.text {
            let mut words = identifiers(text.highlighted());
            while let Some(word) = words.next() {
                if on_the_name {
                    types.insert((word.to_owned(), file.clone()));
                } else if matches!(word, "struct" | "enum" | "union")
                    && let Some(name) = words.next()
                {
                    types.insert((name.to_owned(), file.clone()));
                }
            }
        }
        if dead_code && span.is_primary {
            for kind in ["struct `", "enum `", "union `"] {
                for c in captures(&diagnostic.message, &[kind, "`"]) {
                    types.insert((c[0].to_owned(), file.clone()));
                }
            }
        }
    }
    let named: BTreeSet<Trait> = identifiers(&diagnostic.message)
        .filter_map(Trait::from_name)
        .collect();
    let traits: Vec<Trait> = if dead_code {
        behind_dead_code(&diagnostic.message)
    } else if named.is_empty() {
        Trait::ALL.to_vec()
    } else {
        named.into_iter().collect()
    };
    let mut needs = Vec::new();
    for (type_name, defined_in) in types {
        for &tr in &traits {
            needs.push(Need {
                type_name: type_name.clone(),
                tr,
                defined_in: defined_in.clone(),
            });
        }
    }
    needs
}

/// Every pairing of a quoted name with a handled trait that the error mentions. The search
/// uses it when [`attribute`] finds nothing it can restore.
pub fn attribute_loosely(diagnostic: &Diagnostic) -> Vec<Need> {
    let mut names: BTreeSet<&str> = BTreeSet::new();
    let mut traits: BTreeSet<Trait> = BTreeSet::new();
    for d in diagnostic.with_children() {
        let labels = d.spans.iter().filter_map(|s| s.label.as_deref());
        for text in std::iter::once(d.message.as_str()).chain(labels) {
            traits.extend(identifiers(text).filter_map(Trait::from_name));
            for quoted in quoted(text) {
                names.extend(identifiers(quoted));
            }
        }
    }
    let mut found = BTreeSet::new();
    for name in names {
        for &tr in &traits {
            found.insert((name.to_owned(), tr));
        }
    }
    with_definitions(diagnostic, found)
}

/// The types behind the references of a type mismatch that differs only by them: expected
/// `Vec<Order>`, found `Vec<&Order>`.
///
/// `order.clone()` on a `&Order` copies the reference when `Order` is not `Clone`, and the
/// error then shows up wherever the value is used, without a word about `Clone`. Nothing
/// else that a removed derive does puts a reference where the value was, so the type needs
/// `Clone`.
fn cloned_references(diagnostic: &Diagnostic) -> Vec<&str> {
    let mut names = Vec::new();
    if diagnostic.message != "mismatched types" {
        return names;
    }
    for d in diagnostic.with_children() {
        let labels = d.spans.iter().filter_map(|s| s.label.as_deref());
        for text in std::iter::once(d.message.as_str()).chain(labels) {
            let types = quoted(text);
            for with_references in types.iter().filter(|t| t.contains('&')) {
                let without = with_references.replace('&', "");
                if !types.iter().any(|t| **t == without) {
                    continue;
                }
                // After each `&` comes a path. Its last segment is the name.
                for after in with_references.split('&').skip(1) {
                    let end = after
                        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
                        .unwrap_or(after.len());
                    names.extend(after[..end].rsplit("::").next().filter(|n| !n.is_empty()));
                }
            }
        }
    }
    names
}

/// Adds the defining file to each need, where a span of the error shows the definition.
fn with_definitions(diagnostic: &Diagnostic, found: BTreeSet<(String, Trait)>) -> Vec<Need> {
    // `None` marks a name that the error shows defined in two files.
    let mut files: BTreeMap<&str, Option<&PathBuf>> = BTreeMap::new();
    let mut note = |name, file| {
        files
            .entry(name)
            .and_modify(|known| {
                if *known != Some(file) {
                    *known = None;
                }
            })
            .or_insert(Some(file));
    };
    for d in diagnostic.with_children() {
        for span in &d.spans {
            // A span on the definition: `pub struct Order`.
            for text in &span.text {
                let mut words = identifiers(text.highlighted());
                while let Some(word) = words.next() {
                    if matches!(word, "struct" | "enum" | "union")
                        && let Some(name) = words.next()
                    {
                        note(name, &span.file_name);
                    }
                }
            }
        }
        // The suggestion to add a derive is placed on the definition.
        for c in captures(&d.message, &["consider annotating `", "` with `#[derive("]) {
            if let Some(span) = d.spans.iter().find(|s| s.is_primary) {
                for name in identifiers(c[0]) {
                    note(name, &span.file_name);
                }
            }
        }
    }
    found
        .into_iter()
        .map(|(type_name, tr)| Need {
            defined_in: files.get(type_name.as_str()).copied().flatten().cloned(),
            type_name,
            tr,
        })
        .collect()
}

/// The handled trait that a trait expression names: `Clone`, `serde::Serialize`,
/// `PartialEq<Other>` or `for<'de> Deserialize<'de>`.
fn trait_in(trait_expr: &str) -> Option<Trait> {
    identifiers(trait_expr).find_map(Trait::from_name)
}

/// The trait whose method or associated function has this name.
fn trait_of_item(item: &str) -> Option<Trait> {
    Some(match item {
        "clone" | "clone_from" => Trait::Clone,
        "default" => Trait::Default,
        "eq" | "ne" => Trait::PartialEq,
        "partial_cmp" | "lt" | "le" | "gt" | "ge" => Trait::PartialOrd,
        "cmp" | "max" | "min" | "clamp" => Trait::Ord,
        "hash" => Trait::Hash,
        "fmt" => Trait::Debug,
        "serialize" => Trait::Serialize,
        "deserialize" => Trait::Deserialize,
        _ => return None,
    })
}

/// The identifiers in a piece of text, in order.
fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| word.starts_with(|c: char| c.is_alphabetic() || c == '_') && *word != "_")
}

/// The pieces of text between backticks.
fn quoted(text: &str) -> Vec<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

/// Finds every place where the `parts` follow each other with text in between, and returns
/// the texts in between. A text in between holds no backtick, so it stays inside one quoted
/// piece.
fn captures<'t>(text: &'t str, parts: &[&str]) -> Vec<Vec<&'t str>> {
    let mut all = Vec::new();
    let mut from = 0;
    'next: while let Some(found) = text[from..].find(parts[0]) {
        let start = from + found + parts[0].len();
        from = start;
        let mut at = start;
        let mut between = Vec::new();
        for part in &parts[1..] {
            let Some(found) = text[at..].find(part) else {
                continue 'next;
            };
            let gap = &text[at..at + found];
            if gap.contains('`') {
                continue 'next;
            }
            between.push(gap);
            at += found + part.len();
        }
        all.push(between);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{Span, SpanText};
    use crate::testutil;

    fn diagnostic(message: &str) -> Diagnostic {
        Diagnostic {
            message: message.to_owned(),
            code: None,
            level: "error".into(),
            spans: Vec::new(),
            children: Vec::new(),
        }
    }

    fn span(file: &str, label: Option<&str>, line: &str, highlighted: &str) -> Span {
        let start = line.find(highlighted).unwrap();
        Span {
            file_name: file.into(),
            is_primary: true,
            label: label.map(str::to_owned),
            text: vec![SpanText {
                text: line.to_owned(),
                highlight_start: line[..start].chars().count() + 1,
                highlight_end: line[..start + highlighted.len()].chars().count() + 1,
            }],
            ..Span::default()
        }
    }

    fn pairs(needs: &[Need]) -> Vec<(&str, Trait)> {
        needs.iter().map(|n| (n.type_name.as_str(), n.tr)).collect()
    }

    #[test]
    fn a_mismatch_by_a_reference_is_about_clone() {
        // What `rounds.push(r.clone())` gives when `Round` is not `Clone`.
        let mut error = diagnostic("mismatched types");
        error.children.push(diagnostic(
            "expected struct `Vec<solve::Round>`\n   found struct `Vec<&solve::Round>`",
        ));
        assert_eq!(pairs(&attribute(&error)), [("Round", Trait::Clone)]);

        // What `Config { name, ..self.clone() }` gives: the label alone has the types.
        let mut update = diagnostic("mismatched types");
        let mut on_the_call = span("/w/src/config.rs", None, "..self.clone()", "self.clone()");
        on_the_call.label = Some("expected `Config`, found `&Config`".to_owned());
        update.spans.push(on_the_call);
        assert_eq!(pairs(&attribute(&update)), [("Config", Trait::Clone)]);

        // A mismatch that is not only about references says nothing.
        let mut other = diagnostic("mismatched types");
        other.children.push(diagnostic(
            "expected struct `Vec<Round>`\n   found struct `Vec<&Step>`",
        ));
        assert!(attribute(&other).is_empty());
        assert!(attribute_loosely(&other).is_empty());
    }

    #[test]
    fn captures_take_the_text_between_the_parts() {
        assert_eq!(
            captures(
                "the trait `Eq` is not implemented for `Id`",
                &["the trait `", "` is not implemented for `", "`"]
            ),
            [["Eq", "Id"]]
        );
        assert_eq!(
            captures(
                "`A` doesn't implement `B`, `C` doesn't implement `D`",
                &["`", "` doesn't implement `", "`"]
            )
            .len(),
            2
        );
        assert!(
            captures(
                "`A` and `B` doesn't implement `C`",
                &["the `", "` doesn't implement `", "`"]
            )
            .is_empty()
        );
    }

    #[test]
    fn a_trait_bound_names_the_type_and_the_trait() {
        let needs = attribute(&diagnostic("the trait bound `Id: Eq` is not satisfied"));
        assert_eq!(pairs(&needs), [("Id", Trait::Eq)]);
    }

    #[test]
    fn a_path_or_arguments_on_the_trait_do_not_matter() {
        for message in [
            "the trait bound `Request: serde::Serialize` is not satisfied",
            "the trait `Serialize` is not implemented for `Request`",
        ] {
            assert_eq!(
                pairs(&attribute(&diagnostic(message))),
                [("Request", Trait::Serialize)]
            );
        }
        let needs = attribute(&diagnostic(
            "the trait bound `Reply: Deserialize<'_>` is not satisfied",
        ));
        assert_eq!(pairs(&needs), [("Reply", Trait::Deserialize)]);
        let needs = attribute(&diagnostic(
            "the trait bound `for<'de> Reply: Deserialize<'de>` is not satisfied",
        ));
        assert_eq!(
            pairs(&needs),
            [
                ("Reply", Trait::Deserialize),
                ("de", Trait::Deserialize),
                ("for", Trait::Deserialize)
            ]
        );
    }

    #[test]
    fn every_name_in_a_type_expression_is_returned() {
        let needs = attribute(&diagnostic(
            "the trait bound `Vec<Tag<'_>>: Clone` was not satisfied",
        ));
        assert_eq!(
            pairs(&needs),
            [("Tag", Trait::Clone), ("Vec", Trait::Clone)]
        );
    }

    #[test]
    fn a_trait_that_is_not_handled_gives_nothing() {
        assert_eq!(
            attribute(&diagnostic(
                "the trait bound `Id: Display` is not satisfied"
            )),
            []
        );
        assert_eq!(attribute(&diagnostic("mismatched types")), []);
    }

    #[test]
    fn the_suggested_derive_names_every_trait_and_the_defining_file() {
        let mut error = diagnostic("can't compare `Id` with `Id`");
        let mut help = diagnostic("consider annotating `Id` with `#[derive(PartialEq, Eq)]`");
        help.spans
            .push(span("/w/src/id.rs", None, "pub struct Id(u8);", ""));
        error.children.push(help);
        let needs = attribute(&error);
        assert_eq!(pairs(&needs), [("Id", Trait::PartialEq), ("Id", Trait::Eq)]);
        assert!(
            needs
                .iter()
                .all(|n| n.defined_in == Some("/w/src/id.rs".into()))
        );
    }

    #[test]
    fn a_comparison_is_read_from_its_operator() {
        // Without the notes, as 1.103 words it when the operands are references.
        let read = |message: &str| {
            let error = diagnostic(message);
            pairs(&attribute(&error))
                .into_iter()
                .map(|(name, tr)| (name.to_owned(), tr))
                .collect::<Vec<_>>()
        };
        let eq = [("Pt".to_owned(), Trait::PartialEq)];
        let ord = [("Pt".to_owned(), Trait::PartialOrd)];
        assert_eq!(read("cannot compare `&Pt`"), eq);
        assert_eq!(
            read("binary operation `!=` cannot be applied to type `&Pt`"),
            eq
        );
        assert_eq!(
            read("binary operation `<` cannot be applied to type `&Pt`"),
            ord
        );
        assert_eq!(
            read("binary operation `>=` cannot be applied to type `Pt`"),
            ord
        );
        // Arithmetic is not about a derive.
        assert!(read("binary operation `+` cannot be applied to type `Pt`").is_empty());
    }

    fn warning(lint: &str, message: &str) -> Diagnostic {
        let mut warning = diagnostic(message);
        warning.level = "warning".into();
        warning.code = Some(crate::check::Code { code: lint.into() });
        warning
    }

    #[test]
    fn a_clone_of_a_reference_names_the_type() {
        let mut warning = warning(
            "noop_method_call",
            "call to `.clone()` on a reference in this situation does nothing",
        );
        warning.children.push(diagnostic(
            "the type `Order` does not implement `Clone`, so calling `clone` on `&Order` \
             copies the reference, which does not do anything and can be removed",
        ));
        assert_eq!(pairs(&attribute(&warning)), [("Order", Trait::Clone)]);
    }

    #[test]
    fn dead_code_is_about_the_derives_of_the_type_it_is_in() {
        let mut field = warning("dead_code", "field `name` is never read");
        let mut on_type = span(
            "/w/src/lib.rs",
            Some("field in this struct"),
            "struct Row {",
            "Row",
        );
        on_type.is_primary = false;
        field.spans.push(on_type);
        field
            .spans
            .push(span("/w/src/lib.rs", None, "    name: String,", "name"));
        let needs = attribute(&field);
        assert!(needs.iter().all(|n| n.type_name == "Row"));
        assert!(
            needs
                .iter()
                .all(|n| n.defined_in == Some("/w/src/lib.rs".into()))
        );
        let traits: Vec<Trait> = needs.iter().map(|n| n.tr).collect();
        // The derives that read a field. One that builds the type does not.
        assert_eq!(
            traits,
            [
                Trait::PartialEq,
                Trait::PartialOrd,
                Trait::Hash,
                Trait::Serialize
            ]
        );

        let mut never_built = warning("dead_code", "struct `Draft` is never constructed");
        never_built
            .spans
            .push(span("/w/src/lib.rs", None, "struct Draft {", "Draft"));
        let needs = attribute(&never_built);
        assert!(needs.iter().all(|n| n.type_name == "Draft"));
        // The compilers do not agree on what builds a struct, so it is any of them.
        assert_eq!(needs.len(), 6);
        assert!(needs.iter().any(|n| n.tr == Trait::Default));
        assert!(needs.iter().any(|n| n.tr == Trait::PartialEq));
    }

    #[test]
    fn the_message_of_dead_code_says_which_derives_are_behind_it() {
        let reads = [
            Trait::PartialEq,
            Trait::PartialOrd,
            Trait::Hash,
            Trait::Serialize,
        ];
        let builds = [Trait::Default, Trait::Deserialize];
        for message in [
            "field `name` is never read",
            "fields `a` and `b` are never read",
            "multiple fields are never read",
        ] {
            assert_eq!(behind_dead_code(message), reads, "{message}");
        }
        for message in [
            "variant `Fast` is never constructed",
            "variants `Fast` and `Slow` are never constructed",
            "multiple variants are never constructed",
        ] {
            assert_eq!(behind_dead_code(message), builds, "{message}");
        }
        for message in [
            "struct `Draft` is never constructed",
            "function `helper` is never used",
        ] {
            assert_eq!(behind_dead_code(message).len(), 6, "{message}");
        }
        // The compiler does not count these as a use, or they have no code.
        for tr in [
            Trait::Clone,
            Trait::Debug,
            Trait::Copy,
            Trait::Eq,
            Trait::Ord,
        ] {
            assert!(!behind_dead_code("anything else").contains(&tr));
        }
    }

    #[test]
    fn a_method_that_takes_self_by_value_is_about_copy_on_its_type() {
        let mut convention = warning(
            "clippy::wrong_self_convention",
            "methods called `as_*` usually take `self` by reference or `self` by mutable reference",
        );
        convention.spans.push(span(
            "/w/src/lib.rs",
            None,
            "    fn as_code(self) -> u8 {",
            "self",
        ));
        // Where the method is, the warning does not say.
        assert!(attribute(&convention).is_empty());
        convention
            .children
            .push(diagnostic(&format!("{IN_AN_IMPL_OF}Outcome`")));
        assert_eq!(pairs(&attribute(&convention)), [("Outcome", Trait::Copy)]);
        // The note alone says nothing about another lint.
        convention.code = Some(crate::check::Code {
            code: "clippy::too_many_lines".into(),
        });
        assert!(attribute(&convention).is_empty());
    }

    #[test]
    fn a_missing_eq_is_about_the_type_of_the_derive_it_is_on() {
        let mut missing = warning(
            "clippy::derive_partial_eq_without_eq",
            "you are deriving `PartialEq` and can implement `Eq`",
        );
        let mut on_the_derive = span(
            "/w/src/lib.rs",
            None,
            "#[derive(Debug, PartialEq)]",
            "PartialEq",
        );
        on_the_derive.is_primary = true;
        missing.spans.push(on_the_derive);
        assert!(attribute(&missing).is_empty());
        missing
            .children
            .push(diagnostic(&format!("{ON_A_DERIVE_OF}Unit`")));
        let needs = attribute(&missing);
        assert_eq!(pairs(&needs), [("Unit", Trait::Eq)]);
        assert_eq!(needs[0].defined_in, Some("/w/src/lib.rs".into()));
    }

    #[test]
    fn an_argument_that_is_not_consumed_is_about_copy_on_its_type() {
        let mut by_value = warning(
            "clippy::needless_pass_by_value",
            "this argument is passed by value, but not consumed in the function body",
        );
        let mut on_the_type = span(
            "/w/src/lib.rs",
            None,
            "fn shown(mark: Option<Mark>) -> u8 {",
            "Option<Mark>",
        );
        on_the_type.is_primary = true;
        by_value.spans.push(on_the_type);
        assert_eq!(
            pairs(&attribute(&by_value)),
            [("Option", Trait::Copy), ("Mark", Trait::Copy)]
        );
    }

    #[test]
    fn a_lint_on_the_definition_names_the_trait_it_asks_for() {
        let mut missing = warning(
            "missing_debug_implementations",
            "type does not implement `Debug`; consider adding `#[derive(Debug)]` or a manual implementation",
        );
        missing.spans.push(span(
            "/w/src/lib.rs",
            None,
            "pub struct Shown {",
            "pub struct Shown {",
        ));
        let needs = attribute(&missing);
        assert_eq!(pairs(&needs), [("Shown", Trait::Debug)]);
        assert_eq!(needs[0].defined_in, Some("/w/src/lib.rs".into()));
        // The same text as an error is not read this way.
        missing.level = "error".into();
        assert!(attribute(&missing).is_empty());
    }

    #[test]
    fn a_span_on_the_definition_gives_the_defining_file() {
        let mut error = diagnostic("binary operation `==` cannot be applied to type `Money`");
        let mut note = diagnostic("the foreign item type `Money` doesn't implement `PartialEq`");
        note.spans.push(span(
            "/w/core/src/lib.rs",
            Some("not implement `PartialEq`"),
            "pub struct Money(u8);",
            "pub struct Money",
        ));
        error.children.push(note);
        let needs = attribute(&error);
        assert_eq!(pairs(&needs), [("Money", Trait::PartialEq)]);
        assert_eq!(needs[0].defined_in, Some("/w/core/src/lib.rs".into()));
    }

    #[test]
    fn a_name_defined_in_two_files_has_no_defining_file() {
        let mut error = diagnostic("the trait bound `Wire: Clone` is not satisfied");
        error
            .spans
            .push(span("/w/a.rs", None, "struct Wire;", "struct Wire"));
        error
            .spans
            .push(span("/w/b.rs", None, "struct Wire;", "struct Wire"));
        assert_eq!(attribute(&error)[0].defined_in, None);
    }

    #[test]
    fn a_missing_method_is_read_from_the_candidates() {
        let mut error =
            diagnostic("no method named `clone` found for struct `Flag` in the current scope");
        error.children.push(diagnostic(
            "the following trait defines an item `clone`, perhaps you need to implement it:\ncandidate #1: `Clone`",
        ));
        assert_eq!(pairs(&attribute(&error)), [("Flag", Trait::Clone)]);
    }

    #[test]
    fn a_missing_method_of_another_trait_gives_nothing() {
        let mut error =
            diagnostic("no method named `clone` found for struct `Flag` in the current scope");
        error
            .children
            .push(diagnostic("candidate #1: `my::Duplicate`"));
        assert_eq!(attribute(&error), []);
    }

    #[test]
    fn a_missing_method_without_candidates_is_read_from_its_name() {
        let error =
            diagnostic("no method named `clone` found for struct `Tick` in the current scope");
        assert_eq!(pairs(&attribute(&error)), [("Tick", Trait::Clone)]);
        let error = diagnostic(
            "no function or associated item named `default` found for struct `Conf` in the current scope",
        );
        assert_eq!(pairs(&attribute(&error)), [("Conf", Trait::Default)]);
        let error =
            diagnostic("no method named `frobnicate` found for struct `Tick` in the current scope");
        assert_eq!(attribute(&error), []);
    }

    #[test]
    fn a_move_error_is_about_copy() {
        let mut error = diagnostic("cannot move out of `level` because it is borrowed");
        error.children.push(diagnostic(
            "if `Level` implemented `Clone`, you could clone the value",
        ));
        assert_eq!(pairs(&attribute(&error)), [("Level", Trait::Copy)]);

        let mut error = diagnostic("borrow of moved value: `p`");
        error.spans.push(span(
            "/w/src/lib.rs",
            Some(
                "move occurs because `p` has type `Pt`, which does not implement the `Copy` trait",
            ),
            "let p = Pt(1);",
            "p",
        ));
        assert_eq!(pairs(&attribute(&error)), [("Pt", Trait::Copy)]);
    }

    #[test]
    fn a_field_that_is_not_copy_is_read_from_the_source_line() {
        let mut error = diagnostic("the trait `Copy` cannot be implemented for this type");
        error.spans.push(span(
            "/w/src/lib.rs",
            Some("this field does not implement `Copy`"),
            "    first: First, leaf: Leaf,",
            "leaf: Leaf",
        ));
        assert_eq!(
            pairs(&attribute(&error)),
            [("Leaf", Trait::Copy), ("leaf", Trait::Copy)]
        );
    }

    #[test]
    fn the_loose_reading_pairs_every_quoted_name_with_every_trait() {
        let mut error = diagnostic("something about `Order` and `Vec<Line>`");
        error
            .children
            .push(diagnostic("Clone or Hash might help, `Display` will not"));
        assert_eq!(
            pairs(&attribute_loosely(&error)),
            [
                ("Display", Trait::Clone),
                ("Display", Trait::Hash),
                ("Line", Trait::Clone),
                ("Line", Trait::Hash),
                ("Order", Trait::Clone),
                ("Order", Trait::Hash),
                ("Vec", Trait::Clone),
                ("Vec", Trait::Hash),
            ]
        );
    }

    /// The errors that removing derives from the fixtures gave, recorded with rustc 1.92.0.
    fn recorded() -> Vec<(String, Diagnostic)> {
        #[derive(serde::Deserialize)]
        struct Line {
            fixture: String,
            diagnostic: Diagnostic,
        }
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/diagnostics/rustc-1.92.0.jsonl"
        );
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Line>(line).unwrap())
            .map(|line| (line.fixture, line.diagnostic))
            .collect()
    }

    #[test]
    fn every_recorded_error_but_one_names_a_derive_of_its_fixture() {
        let recorded = recorded();
        assert!(recorded.len() > 50);
        let mut unattributed = Vec::new();
        for (fixture, error) in recorded {
            let dir = testutil::fixture(&fixture);
            let mut derives = BTreeSet::new();
            for file in testutil::rust_files(&dir) {
                let source = std::fs::read_to_string(&file).unwrap();
                for ty in crate::scan::scan(&source).unwrap() {
                    for derived in ty.derive_attrs.iter().flat_map(|a| &a.traits) {
                        if let Some(tr) = derived.handled {
                            derives.insert((ty.name.clone(), tr));
                        }
                    }
                }
            }
            let named = |needs: Vec<Need>| {
                needs
                    .iter()
                    .any(|n| derives.contains(&(n.type_name.clone(), n.tr)))
            };
            if !named(attribute(&error)) {
                assert!(!named(attribute_loosely(&error)));
                unattributed.push((fixture, error.message));
            }
        }
        // `assert_eq!(level, { level })` once `Level` is `Clone` again but not `Copy`: the
        // error names the variable and no type. Bisection finds this one.
        assert_eq!(
            unattributed,
            [(
                "copy".to_owned(),
                "cannot move out of `level` because it is borrowed".to_owned()
            )]
        );
    }
}
