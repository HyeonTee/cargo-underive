//! The search: which candidates can be removed (ADR-0001, ADR-0002).
//!
//! It removes every candidate, compiles, restores the ones the errors point to, and repeats.
//! When the errors of a round point to nothing it can restore, it bisects: it tries one half
//! of what is still removed, then the other.
//!
//! A set of derives is returned as unused only after a compile without exactly that set has
//! succeeded. Reading the errors only decides how many compiles that takes.
//!
//! A guess can restore a derive that is not used. During bisection the half that is not
//! being tried is present, and its derives can ask for others: a derived `PartialEq` on a
//! struct needs `PartialEq` on the types of its fields. If that half turns out to be unused,
//! what it asked for stays restored. So after a search that had to guess, the candidates
//! that were restored from the first guess on are tried again on top of the result, until
//! that finds nothing more.
//!
//! An error that names a type by a name that several types have is such a guess as well, when
//! nothing in it tells them apart.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::attribute::{self, Need};
use crate::check::{Diagnostic, Source};
use crate::scan::Trait;
use crate::workspace::{Build, BuildError, Candidate, DeriveId};

/// What a round did after its compile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// The compile succeeded.
    Compiled,
    /// The errors named the derives to restore.
    Restored,
    /// Only the loose reading of the errors named derives to restore.
    RestoredLoosely,
    /// The errors named derives only by a name that several types have: all of those are
    /// restored.
    RestoredByName,
    /// The errors named nothing: the removed candidates are split in two (bisection).
    Split,
    /// As [`Step::RestoredByName`], in the second look: the types that share a name are
    /// tried apart from the rest.
    SplitByName,
    /// The errors named nothing and one candidate was left: it is used.
    Isolated,
}

/// One compile, for showing progress.
#[derive(Debug, Clone)]
pub struct Round {
    pub number: usize,
    /// How many candidates were removed in this compile.
    pub removed: usize,
    pub errors: usize,
    pub step: Step,
    /// How many candidates the round restored.
    pub restored: usize,
    /// The errors of a round that had to guess, each as one line: the precise reading
    /// named no removed derive in them.
    pub unread: Vec<String>,
    /// Where the errors are from.
    pub errors_from: Source,
}

pub struct Found {
    pub unused: BTreeSet<DeriveId>,
    pub rounds: usize,
    /// The candidates that are used only in the sense of ADR-0008: the workspace compiles
    /// without them, with a warning it does not have now. Each has the message of that
    /// warning.
    pub kept_for_warnings: BTreeMap<DeriveId, String>,
}

/// Finds the unused derives among `candidates`.
///
/// The workspace must compile with nothing removed. `on_round` is called after each compile.
///
/// `defaults` has, for each type with defaulted type parameters, the types named in the
/// defaults (`Workspace::defaults`).
pub fn search(
    candidates: &[Candidate],
    defaults: &BTreeMap<String, BTreeSet<String>>,
    build: &mut dyn Build,
    on_round: &mut dyn FnMut(&Round),
) -> Result<Found, BuildError> {
    let mut search = Search {
        candidates,
        defaults,
        build,
        on_round,
        rounds: 0,
        open: None,
        looking_again: false,
        failed: BTreeMap::new(),
        kept_for_warnings: BTreeMap::new(),
    };
    let all: BTreeSet<DeriveId> = candidates.iter().map(|c| c.id).collect();
    let mut unused = if all.is_empty() {
        all
    } else {
        search.settle(&BTreeSet::new(), all)?
    };
    // What a search restores before its first guess is used, but for a type that was wrongly
    // taken to be the nearest of its name. So only what was still removed at that point is
    // worth another look.
    search.looking_again = true;
    while let Some(open) = search.open.take() {
        let again: BTreeSet<DeriveId> = open.difference(&unused).copied().collect();
        if again.is_empty() {
            break;
        }
        let more = search.settle(&unused, again)?;
        if more.is_empty() {
            break;
        }
        unused.extend(more);
    }
    // A second look may have removed what a guess had restored.
    let mut kept_for_warnings = search.kept_for_warnings;
    kept_for_warnings.retain(|id, _| !unused.contains(id));
    Ok(Found {
        unused,
        rounds: search.rounds,
        kept_for_warnings,
    })
}

/// The removed candidates that the errors of a round name.
#[derive(Default)]
struct Named {
    /// The error shows which candidate it means.
    sure: BTreeSet<DeriveId>,
    /// The candidates of several types that share the name in the error.
    unclear: BTreeSet<DeriveId>,
}

struct Search<'a> {
    candidates: &'a [Candidate],
    defaults: &'a BTreeMap<String, BTreeSet<String>>,
    build: &'a mut dyn Build,
    on_round: &'a mut dyn FnMut(&Round),
    rounds: usize,
    /// What was removed, apart from the base, at the first round that had to guess.
    open: Option<BTreeSet<DeriveId>>,
    /// The search is done, and what its guesses restored is tried again.
    looking_again: bool,
    /// The removed sets that did not compile, each with its errors and where they are from.
    failed: BTreeMap<BTreeSet<DeriveId>, (Vec<Diagnostic>, Source)>,
    /// The candidates that were restored for a new warning, each with its message.
    kept_for_warnings: BTreeMap<DeriveId, String>,
}

impl Search<'_> {
    /// Returns a part of `trying` that can be removed on top of `base`.
    ///
    /// The workspace compiles without `base`. The same holds for `base` with the returned
    /// set, because a compile of exactly that has succeeded.
    fn settle(
        &mut self,
        base: &BTreeSet<DeriveId>,
        mut trying: BTreeSet<DeriveId>,
    ) -> Result<BTreeSet<DeriveId>, BuildError> {
        loop {
            let removed: BTreeSet<DeriveId> = base.union(&trying).copied().collect();
            // A set that did not compile before is not compiled again: its errors are known.
            // That is not a round, and nothing is shown for it.
            let known = self.failed.get(&removed).cloned();
            let compiled = known.is_none();
            let (errors, errors_from) = match known {
                Some(known) => known,
                None => {
                    let outcome = self.build.build(&removed)?;
                    self.rounds += 1;
                    if outcome.success {
                        (self.on_round)(&Round {
                            number: self.rounds,
                            removed: removed.len(),
                            errors: 0,
                            step: Step::Compiled,
                            restored: 0,
                            unread: Vec::new(),
                            errors_from: Source::Compiler,
                        });
                        return Ok(trying);
                    }
                    let failed = (outcome.errors, outcome.errors_from);
                    self.failed.insert(removed.clone(), failed.clone());
                    failed
                }
            };
            let mut round = Round {
                number: self.rounds,
                removed: removed.len(),
                errors: errors.len(),
                step: Step::Restored,
                restored: 0,
                unread: Vec::new(),
                errors_from,
            };

            let mut read: fn(&Diagnostic) -> Vec<Need> = attribute::attribute;
            let mut named = self.named(&errors, &trying, read);
            if named.sure.is_empty() && named.unclear.is_empty() {
                read = attribute::attribute_loosely;
                named = self.named(&errors, &trying, read);
                round.step = Step::RestoredLoosely;
                round.unread = errors.iter().map(one_line).collect();
                self.open.get_or_insert_with(|| trying.clone());
            }
            // What is unclear waits: the error is still there in the next round, and may be
            // gone with what is sure.
            let Named {
                sure: mut restore,
                unclear,
            } = named;
            if restore.is_empty() && !unclear.is_empty() {
                self.open.get_or_insert_with(|| trying.clone());
                if self.looking_again {
                    round.step = Step::SplitByName;
                } else {
                    round.step = Step::RestoredByName;
                    restore.clone_from(&unclear);
                }
            }
            if !restore.is_empty() {
                if errors_from == Source::NewWarnings {
                    for warning in &errors {
                        let named = self.named(std::slice::from_ref(warning), &trying, read);
                        let named = named.sure.union(&named.unclear);
                        let named = named.filter(|id| restore.contains(id)).copied();
                        self.keep_for(warning, named.collect());
                    }
                }
                round.restored = restore.len();
                self.show(compiled, &round);
                trying.retain(|id| !restore.contains(id));
                if trying.is_empty() {
                    return Ok(trying);
                }
                continue;
            }

            self.open.get_or_insert_with(|| trying.clone());
            if trying.len() == 1 {
                if let (Source::NewWarnings, Some(warning)) = (errors_from, errors.first()) {
                    self.keep_for(warning, trying.clone());
                }
                round.step = Step::Isolated;
                round.restored = 1;
                self.show(compiled, &round);
                return Ok(BTreeSet::new());
            }
            let second: BTreeSet<DeriveId> = if unclear.is_empty() || unclear == trying {
                // The ids are in source order, so each half keeps the derives of a type and
                // of a file together as far as it can.
                trying.iter().skip(trying.len() / 2).copied().collect()
            } else {
                unclear
            };
            if round.step != Step::SplitByName {
                round.step = Step::Split;
            }
            self.show(compiled, &round);
            let first: BTreeSet<DeriveId> = trying.difference(&second).copied().collect();
            let mut unused = self.settle(base, first)?;
            let with_first: BTreeSet<DeriveId> = base.union(&unused).copied().collect();
            unused.extend(self.settle(&with_first, second)?);
            return Ok(unused);
        }
    }

    /// Notes that these candidates are restored because of this warning.
    fn keep_for(&mut self, warning: &Diagnostic, candidates: BTreeSet<DeriveId>) {
        let message = warning.message.lines().next().unwrap_or("");
        for id in candidates {
            self.kept_for_warnings
                .entry(id)
                .or_insert_with(|| message.to_owned());
        }
    }

    /// Reports a round, unless nothing was compiled for it.
    fn show(&mut self, compiled: bool, round: &Round) {
        if compiled {
            (self.on_round)(round);
        }
    }

    /// The candidates in `trying` that the errors name, by the given reading.
    fn named(
        &self,
        errors: &[Diagnostic],
        trying: &BTreeSet<DeriveId>,
        read: fn(&Diagnostic) -> Vec<Need>,
    ) -> Named {
        let mut named = Named::default();
        let needs = errors
            .iter()
            .flat_map(|error| read(error).into_iter().map(move |need| (error, need)));
        for (error, need) in needs {
            // A trait cannot be implemented without the traits it builds on, so those are
            // restored in the same round.
            for &tr in with_supertraits(need.tr) {
                let matches: Vec<&Candidate> = self
                    .candidates
                    .iter()
                    .filter(|c| {
                        c.type_name == need.type_name && c.tr == tr && trying.contains(&c.id)
                    })
                    .collect();
                // Types that share the name are told apart by the defining file, when the
                // error shows it and it is one of theirs, and otherwise by how near they are
                // to the error.
                let defined_in = need
                    .defined_in
                    .as_ref()
                    .map(|file| crate::workspace::resolved(file).unwrap_or_else(|_| file.clone()));
                let in_file: Vec<&Candidate> = matches
                    .iter()
                    .copied()
                    .filter(|c| Some(&c.file) == defined_in.as_ref())
                    .collect();
                let chosen = if in_file.is_empty() { matches } else { in_file };
                let chosen = nearest(chosen, error);
                match chosen.as_slice() {
                    [] => {
                        let behind = self.behind_defaults(&need.type_name, tr, trying);
                        named.sure.extend(behind);
                    }
                    [one] => {
                        named.sure.insert(one.id);
                    }
                    several => named.unclear.extend(several.iter().map(|c| c.id)),
                }
            }
        }
        named.unclear.retain(|id| !named.sure.contains(id));
        named
    }

    /// The candidates in `trying` that an error about `type_name` can stand for when the
    /// derive of the type itself is in place.
    ///
    /// For `struct Plan<S = Step>`, an error shows `Plan<Step>` as `Plan`. A derive on
    /// `Plan` asks the same trait of `S`, so `Plan` is without `Debug` when `Step` is, and
    /// the error then names `Plan` alone.
    fn behind_defaults(
        &self,
        type_name: &str,
        tr: Trait,
        trying: &BTreeSet<DeriveId>,
    ) -> BTreeSet<DeriveId> {
        let mut behind = BTreeSet::new();
        let mut seen: BTreeSet<&str> = BTreeSet::from([type_name]);
        let mut next: Vec<&str> = vec![type_name];
        while let Some(outer) = next.pop() {
            for default in self.defaults.get(outer).into_iter().flatten() {
                if !seen.insert(default) {
                    continue;
                }
                let removed: Vec<DeriveId> = self
                    .candidates
                    .iter()
                    .filter(|c| c.type_name == *default && c.tr == tr && trying.contains(&c.id))
                    .map(|c| c.id)
                    .collect();
                // A default whose derive is in place can have defaults of its own.
                if removed.is_empty() {
                    next.push(default);
                }
                behind.extend(removed);
            }
        }
        behind
    }
}

/// The candidates whose files share the most directories with the place of the error.
///
/// Code mostly uses the type of its own module or crate when another one has the same name.
/// If the error is about a type further away, it is still there in the next round, and the
/// nearer one is no longer among the removed.
fn nearest<'c>(candidates: Vec<&'c Candidate>, error: &Diagnostic) -> Vec<&'c Candidate> {
    if candidates.len() < 2 {
        return candidates;
    }
    let primary = error.spans.iter().filter(|span| span.is_primary);
    let places: Vec<PathBuf> = primary
        .map(|span| &span.call_site().file_name)
        .map(|file| crate::workspace::resolved(file).unwrap_or_else(|_| file.clone()))
        .collect();
    let shared = |candidate: &Candidate| {
        let with = |place: &PathBuf| {
            let parts = place.components().zip(candidate.file.components());
            parts.take_while(|(a, b)| a == b).count()
        };
        places.iter().map(with).max().unwrap_or(0)
    };
    let most = candidates.iter().map(|c| shared(c)).max();
    let near = candidates.into_iter();
    near.filter(|c| Some(shared(c)) == most).collect()
}

/// An error on one line: its code, its message and where it is.
fn one_line(error: &Diagnostic) -> String {
    let mut line = String::new();
    if let Some(code) = error.code() {
        line.push_str(code);
        line.push_str(": ");
    }
    line.push_str(error.message.lines().next().unwrap_or(""));
    if let Some(span) = error.spans.iter().find(|s| s.is_primary) {
        line.push_str(&format!(
            " ({}:{})",
            span.file_name.display(),
            span.line_start
        ));
    }
    line
}

/// The trait and the traits its derive needs on the same type.
fn with_supertraits(tr: Trait) -> &'static [Trait] {
    match tr {
        Trait::Copy => &[Trait::Copy, Trait::Clone],
        Trait::Eq => &[Trait::Eq, Trait::PartialEq],
        Trait::PartialOrd => &[Trait::PartialOrd, Trait::PartialEq],
        Trait::Ord => &[Trait::Ord, Trait::PartialOrd, Trait::Eq, Trait::PartialEq],
        Trait::Debug => &[Trait::Debug],
        Trait::Clone => &[Trait::Clone],
        Trait::PartialEq => &[Trait::PartialEq],
        Trait::Hash => &[Trait::Hash],
        Trait::Default => &[Trait::Default],
        Trait::Serialize => &[Trait::Serialize],
        Trait::Deserialize => &[Trait::Deserialize],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{Check, Outcome};
    use crate::edit::DeriveRef;
    use crate::testutil;
    use crate::workspace::{Tree, Workspace};

    fn id(n: usize) -> DeriveId {
        DeriveId {
            file: 0,
            at: DeriveRef {
                ty: n,
                attr: 0,
                tr: 0,
            },
        }
    }

    /// Candidate `n` is `Clone` on the type `T<n>`, all in one file.
    fn candidates(count: usize) -> Vec<Candidate> {
        (0..count)
            .map(|n| Candidate {
                id: id(n),
                type_name: format!("T{n}"),
                tr: Trait::Clone,
                file: "/w/src/lib.rs".into(),
                line: n + 1,
                in_reach_of_doc_tests: false,
            })
            .collect()
    }

    fn error(message: String) -> Diagnostic {
        Diagnostic {
            message,
            code: None,
            level: "error".into(),
            spans: Vec::new(),
            children: Vec::new(),
        }
    }

    /// A workspace that is described by a function from the removed set to the errors.
    struct Fake<F: FnMut(&BTreeSet<DeriveId>) -> Vec<Diagnostic>> {
        errors: F,
        builds: Vec<BTreeSet<DeriveId>>,
    }

    impl<F: FnMut(&BTreeSet<DeriveId>) -> Vec<Diagnostic>> Build for Fake<F> {
        fn build(&mut self, removed: &BTreeSet<DeriveId>) -> Result<Outcome, BuildError> {
            self.builds.push(removed.clone());
            let errors = (self.errors)(removed);
            Ok(Outcome {
                success: errors.is_empty(),
                errors,
                compiled: BTreeSet::new(),
                in_libraries: BTreeSet::new(),
                rebuilt: BTreeSet::new(),
                unused_imports: Vec::new(),
                warnings: Vec::new(),
                errors_from: Source::Compiler,
            })
        }
    }

    fn run<F: FnMut(&BTreeSet<DeriveId>) -> Vec<Diagnostic>>(
        count: usize,
        errors: F,
    ) -> (Found, Vec<Round>, Vec<BTreeSet<DeriveId>>) {
        let mut fake = Fake {
            errors,
            builds: Vec::new(),
        };
        let mut rounds = Vec::new();
        let found = search(&candidates(count), &BTreeMap::new(), &mut fake, &mut |r| {
            rounds.push(r.clone())
        })
        .unwrap();
        // The promise of the module: the result is a set that was compiled and passed.
        let passed = fake
            .builds
            .iter()
            .any(|b| *b == found.unused && (fake.errors)(b).is_empty());
        assert!(
            passed || found.unused.is_empty(),
            "the result was never compiled"
        );
        assert_eq!(found.rounds, rounds.len());
        (found, rounds, fake.builds)
    }

    fn ids(ns: &[usize]) -> BTreeSet<DeriveId> {
        ns.iter().map(|&n| id(n)).collect()
    }

    #[test]
    fn no_candidates_need_no_compile() {
        let (found, rounds, _) = run(0, |_| panic!("no compile"));
        assert_eq!(found.unused, ids(&[]));
        assert!(rounds.is_empty());
    }

    #[test]
    fn everything_is_unused_when_the_first_compile_passes() {
        let (found, rounds, _) = run(5, |_| Vec::new());
        assert_eq!(found.unused, ids(&[0, 1, 2, 3, 4]));
        assert_eq!(rounds.len(), 1);
        assert_eq!(rounds[0].step, Step::Compiled);
    }

    #[test]
    fn named_derives_are_restored_round_by_round() {
        // 1 and 3 are used. The error for 3 only shows once 1 is back.
        let (found, rounds, _) = run(5, |removed| {
            if removed.contains(&id(1)) {
                vec![error("the trait bound `T1: Clone` is not satisfied".into())]
            } else if removed.contains(&id(3)) {
                vec![error("the trait bound `T3: Clone` is not satisfied".into())]
            } else {
                Vec::new()
            }
        });
        assert_eq!(found.unused, ids(&[0, 2, 4]));
        let steps: Vec<Step> = rounds.iter().map(|r| r.step).collect();
        assert_eq!(steps, [Step::Restored, Step::Restored, Step::Compiled]);
        assert_eq!(rounds[0].removed, 5);
        assert_eq!(rounds[1].removed, 4);
    }

    #[test]
    fn an_error_that_names_nothing_removed_does_not_restore() {
        // The error names a type that is not a candidate, so it is as good as silent.
        let (found, _, _) = run(2, |removed| {
            if removed.contains(&id(0)) {
                vec![error(
                    "the trait bound `Elsewhere: Clone` is not satisfied".into(),
                )]
            } else {
                Vec::new()
            }
        });
        assert_eq!(found.unused, ids(&[1]));
    }

    #[test]
    fn the_loose_reading_is_used_when_the_precise_one_names_nothing() {
        let (found, rounds, _) = run(3, |removed| {
            if removed.contains(&id(2)) {
                vec![error("something new about `T2` and Clone".into())]
            } else {
                Vec::new()
            }
        });
        assert_eq!(found.unused, ids(&[0, 1]));
        assert_eq!(rounds[0].step, Step::RestoredLoosely);
    }

    fn silent(used: &'static [usize]) -> impl FnMut(&BTreeSet<DeriveId>) -> Vec<Diagnostic> {
        move |removed| {
            if used.iter().any(|&n| removed.contains(&id(n))) {
                vec![error(
                    "cannot move out of `x` because it is borrowed".into(),
                )]
            } else {
                Vec::new()
            }
        }
    }

    #[test]
    fn bisection_finds_one_used_derive_among_many() {
        let (found, rounds, _) = run(64, silent(&[37]));
        let expected: BTreeSet<DeriveId> = (0..64).filter(|&n| n != 37).map(id).collect();
        assert_eq!(found.unused, expected);
        assert!(rounds.len() <= 2 * 6 + 2, "{} compiles", rounds.len());
        // A set that is known not to compile is not compiled again. That also settles 37
        // itself, as the last one left in such a set.
        let steps: Vec<Step> = rounds.iter().map(|r| r.step).collect();
        assert!(!steps.contains(&Step::Isolated), "{steps:?}");
        assert!(rounds.len() <= 10, "{} compiles", rounds.len());
    }

    #[test]
    fn bisection_finds_every_used_derive() {
        for used in [
            &[0usize][..],
            &[15],
            &[0, 15],
            &[3, 4, 11],
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        ] {
            let used: &'static [usize] = Vec::leak(used.to_vec());
            let (found, _, _) = run(16, silent(used));
            let expected: BTreeSet<DeriveId> =
                (0..16).filter(|n| !used.contains(n)).map(id).collect();
            assert_eq!(found.unused, expected, "{used:?}");
        }
    }

    #[test]
    fn bisection_and_reading_work_together() {
        // 2 is used and silent. 9 is used and named, but only once 2 is back.
        let (found, _, _) = run(12, |removed| {
            if removed.contains(&id(2)) {
                vec![error("no type here".into())]
            } else if removed.contains(&id(9)) {
                vec![error("`T9` doesn't implement `Clone`".into())]
            } else {
                Vec::new()
            }
        });
        let expected: BTreeSet<DeriveId> = (0..12).filter(|&n| n != 2 && n != 9).map(id).collect();
        assert_eq!(found.unused, expected);
    }

    #[test]
    fn a_derive_that_bisection_restored_for_an_unused_one_is_found_in_the_end() {
        // 3 is used and silent. 0 is only needed while 2 is there, and 2 is unused: think
        // of `PartialEq` on a field's type and on the struct. Bisection tries 0 while 2 is
        // present and restores it.
        let world = |removed: &BTreeSet<DeriveId>| {
            if removed.contains(&id(3)) {
                vec![error("no type here".into())]
            } else if removed.contains(&id(0)) && !removed.contains(&id(2)) {
                vec![error("`T0` doesn't implement `Clone`".into())]
            } else {
                Vec::new()
            }
        };
        let (found, rounds, builds) = run(4, world);
        assert_eq!(found.unused, ids(&[0, 1, 2]));
        // No set is compiled twice: the second look knows that 3 is used.
        let distinct: BTreeSet<_> = builds.iter().collect();
        assert_eq!(distinct.len(), builds.len(), "{builds:?}");
        assert!(rounds.iter().any(|r| r.unread == ["no type here"]));
        // The first search ends with 1 and 2; the second look adds 0.
        assert!(builds.contains(&ids(&[1, 2])));
        assert!(rounds.len() <= 10, "{} compiles", rounds.len());
    }

    #[test]
    fn a_search_that_never_guessed_is_not_repeated() {
        let mut compiles = 0;
        let (found, rounds, _) = run(3, |removed| {
            compiles += 1;
            if removed.contains(&id(1)) {
                vec![error("`T1` doesn't implement `Clone`".into())]
            } else {
                Vec::new()
            }
        });
        assert_eq!(found.unused, ids(&[0, 2]));
        assert_eq!(rounds.len(), 2);
    }

    #[test]
    fn a_derive_that_only_fails_next_to_another_is_handled() {
        // Not monotone: removing 0 alone fails, removing 0 and 1 together passes (as with
        // `Clone` under a `Copy` that is removed too). Both are unused together.
        let (found, _, _) = run(2, |removed| {
            if removed.contains(&id(0)) && !removed.contains(&id(1)) {
                vec![error("silent".into())]
            } else {
                Vec::new()
            }
        });
        assert_eq!(found.unused, ids(&[0, 1]));
    }

    #[test]
    fn supertraits_are_restored_with_the_trait() {
        let mut both = candidates(2);
        both[0].type_name = "Pt".into();
        both[0].tr = Trait::Copy;
        both[1].type_name = "Pt".into();
        both[1].tr = Trait::Clone;
        let mut fake = Fake {
            errors: |removed: &BTreeSet<DeriveId>| {
                if removed.is_empty() {
                    Vec::new()
                } else {
                    vec![error("move occurs because `p` has type `Pt`, which does not implement the `Copy` trait".into())]
                }
            },
            builds: Vec::new(),
        };
        let found = search(&both, &BTreeMap::new(), &mut fake, &mut |_| {}).unwrap();
        assert_eq!(found.unused, ids(&[]));
        assert_eq!(found.rounds, 1);
    }

    #[test]
    fn types_with_one_name_are_told_apart_by_the_defining_file() {
        let mut two = candidates(2);
        for (candidate, file) in two.iter_mut().zip(["/w/src/a.rs", "/w/src/b.rs"]) {
            candidate.type_name = "Wire".into();
            candidate.file = file.into();
        }
        let mut fake = Fake {
            errors: |removed: &BTreeSet<DeriveId>| {
                if !removed.contains(&id(0)) {
                    return Vec::new();
                }
                let mut help = error("consider annotating `Wire` with `#[derive(Clone)]`".into());
                help.spans.push(crate::check::Span {
                    file_name: "/w/src/a.rs".into(),
                    is_primary: true,
                    ..Default::default()
                });
                let mut e = error("the trait bound `Wire: Clone` is not satisfied".into());
                e.children.push(help);
                vec![e]
            },
            builds: Vec::new(),
        };
        let found = search(&two, &BTreeMap::new(), &mut fake, &mut |_| {}).unwrap();
        assert_eq!(found.unused, ids(&[1]));
    }

    /// Candidates for `Clone` on types that are all called `Config`, one in each file.
    fn configs(files: &[&str]) -> Vec<Candidate> {
        let mut configs = candidates(files.len());
        for (candidate, file) in configs.iter_mut().zip(files) {
            candidate.type_name = "Config".into();
            candidate.file = file.into();
        }
        configs
    }

    fn about_config(file: &str) -> Diagnostic {
        let mut e = error("`Vec<Config>` doesn't implement `Clone`".into());
        e.spans.push(crate::check::Span {
            file_name: file.into(),
            is_primary: true,
            ..Default::default()
        });
        e
    }

    fn search_configs<F: FnMut(&BTreeSet<DeriveId>) -> Vec<Diagnostic>>(
        candidates: &[Candidate],
        errors: F,
    ) -> (BTreeSet<DeriveId>, Vec<Step>) {
        let mut fake = Fake {
            errors,
            builds: Vec::new(),
        };
        let mut steps = Vec::new();
        let found = search(candidates, &BTreeMap::new(), &mut fake, &mut |r| {
            steps.push(r.step)
        });
        (found.unwrap().unused, steps)
    }

    #[test]
    fn of_types_with_one_name_the_nearest_to_the_error_is_restored() {
        let configs = configs(&["/w/a/src/config.rs", "/w/b/src/config.rs", "/w/src/lib.rs"]);
        let (unused, steps) = search_configs(&configs, |removed| {
            let used = removed.contains(&id(1));
            used.then(|| about_config("/w/b/src/user/mod.rs"))
                .into_iter()
                .collect()
        });
        assert_eq!(unused, ids(&[0, 2]));
        assert_eq!(steps, [Step::Restored, Step::Compiled]);
    }

    #[test]
    fn a_type_that_is_not_the_nearest_is_restored_in_the_next_round() {
        let configs = configs(&["/w/a/src/config.rs", "/w/b/src/config.rs"]);
        let (unused, steps) = search_configs(&configs, |removed| {
            let used = removed.contains(&id(1));
            used.then(|| about_config("/w/a/src/lib.rs"))
                .into_iter()
                .collect()
        });
        assert_eq!(unused, ids(&[]));
        assert_eq!(steps, [Step::Restored, Step::Restored]);
    }

    #[test]
    fn an_error_in_a_macro_is_at_the_call_of_the_macro() {
        let configs = configs(&["/w/a/src/config.rs", "/w/b/src/config.rs"]);
        let (unused, _) = search_configs(&configs, |removed| {
            let mut e = about_config("/rustc/0/library/core/src/macros/mod.rs");
            let call = about_config("/w/b/src/lib.rs").spans.remove(0);
            e.spans[0].expansion = Some(Box::new(crate::check::Expansion { span: call }));
            let used = removed.contains(&id(1));
            used.then_some(e).into_iter().collect()
        });
        assert_eq!(unused, ids(&[0]));
    }

    #[test]
    fn types_that_nothing_tells_apart_are_tried_again_in_the_end() {
        // 0 and 1 are in one file, and 3 is only needed while 0 is there.
        let mut four = candidates(4);
        for candidate in &mut four[..2] {
            candidate.type_name = "Config".into();
        }
        let (unused, steps) = search_configs(&four, |removed| {
            if removed.contains(&id(1)) {
                vec![about_config("/w/src/lib.rs")]
            } else if removed.contains(&id(3)) && !removed.contains(&id(0)) {
                vec![error("`T3` doesn't implement `Clone`".into())]
            } else {
                Vec::new()
            }
        });
        assert_eq!(unused, ids(&[0, 2, 3]));
        assert_eq!(steps[..2], [Step::RestoredByName, Step::Restored]);
        assert!(steps.len() <= 8, "{steps:?}");
    }

    /// Searches a copy of a fixture with the real compiler and compares with `unused.txt`.
    fn fixture_gives_its_answer(name: &str) {
        let copy = testutil::copy_of(name, &format!("solve-{name}"));
        let workspace = Workspace::load(&copy).unwrap();
        assert!(workspace.skipped.is_empty());
        let request = crate::configure::Request::default();
        let baseline =
            crate::configure::baseline(&workspace, &Check::new(&workspace.root), &request).unwrap();
        assert!(baseline.left_out.is_empty());
        let candidates = workspace.candidates(&baseline.seen);

        let mut rounds = Vec::new();
        let found = {
            let mut files = testutil::files(&copy);
            let mut tree = Tree::new(&workspace, baseline.checks.clone(), &mut files);
            if candidates.iter().any(|c| c.in_reach_of_doc_tests) {
                let doc_tests = crate::configure::doc_tests(&baseline.checks).unwrap();
                tree = tree.with_doc_tests(doc_tests, &candidates);
            }
            let defaults = &workspace.defaults;
            search(&candidates, defaults, &mut tree, &mut |r| {
                rounds.push(r.clone())
            })
            .unwrap()
        };

        let unused: BTreeSet<(String, String, String)> = candidates
            .iter()
            .filter(|c| found.unused.contains(&c.id))
            .map(|c| {
                let relative = c.file.strip_prefix(&workspace.root).unwrap();
                (
                    testutil::slashes(relative),
                    c.type_name.clone(),
                    c.tr.name().to_owned(),
                )
            })
            .collect();
        let steps: Vec<Step> = rounds.iter().map(|r| r.step).collect();
        eprintln!("{name}: {} candidates, {steps:?}", candidates.len());
        let expected: BTreeSet<_> = testutil::unused(&testutil::fixture(name))
            .into_iter()
            .collect();
        assert_eq!(unused, expected, "{name}: {rounds:#?}");
        // A guess costs compiles and never shows in the answer. A compiler that words an
        // error in a way `attribute` does not read is noticed here.
        assert!(
            steps
                .iter()
                .all(|step| matches!(step, Step::Restored | Step::Compiled)),
            "{name} was searched with a guess: {rounds:#?}"
        );

        // The copy is what it was, byte for byte.
        for file in &workspace.files {
            assert_eq!(std::fs::read_to_string(&file.path).unwrap(), file.source);
        }
    }

    /// Searches the workspace at `UNDERIVE_SEARCH` and prints what it finds. The files are
    /// edited in place and put back, so run it on a clean checkout.
    #[test]
    #[ignore = "a development aid, run by hand"]
    fn search_tree() {
        let dir = std::path::PathBuf::from(std::env::var("UNDERIVE_SEARCH").unwrap());
        let workspace = Workspace::load(&dir).unwrap();
        for (path, why) in &workspace.skipped {
            println!("skipped {}: {why}", path.display());
        }
        let started = std::time::Instant::now();
        let request = crate::configure::Request::default();
        let baseline =
            crate::configure::baseline(&workspace, &Check::new(&workspace.root), &request).unwrap();
        println!("left out: {:?}", baseline.left_out);
        println!("baseline {:.1}s", started.elapsed().as_secs_f32());
        let candidates = workspace.candidates(&baseline.seen);
        println!("{} candidates", candidates.len());
        let mut files = testutil::files(&workspace.root);
        let mut tree = Tree::new(&workspace, baseline.checks.clone(), &mut files);
        let mut last = std::time::Instant::now();
        let found = search(&candidates, &workspace.defaults, &mut tree, &mut |r| {
            println!("{r:?} {:.1}s", last.elapsed().as_secs_f32());
            last = std::time::Instant::now();
        })
        .unwrap();
        drop(files);
        for c in candidates.iter().filter(|c| found.unused.contains(&c.id)) {
            let relative = c.file.strip_prefix(&workspace.root).unwrap().display();
            println!("{relative}:{} {} {}", c.line, c.type_name, c.tr.name());
        }
        let seconds = started.elapsed().as_secs_f32();
        println!(
            "{} unused, {} rounds, {seconds:.1}s",
            found.unused.len(),
            found.rounds
        );
    }

    macro_rules! fixtures {
        ($($test:ident: $name:literal,)*) => {$(
            #[test]
            fn $test() {
                fixture_gives_its_answer($name);
            }
        )*};
    }

    fixtures! {
        fixture_basic: "basic",
        fixture_chains: "chains",
        fixture_copy: "copy",
        fixture_formatting: "formatting",
        fixture_generic: "generic",
        fixture_helpers: "helpers",
        fixture_not_candidates: "not-candidates",
        fixture_same_name: "same-name",
        fixture_names_apart: "names-apart",
        fixture_serde: "serde",
        fixture_targets: "targets",
        fixture_third_party: "third-party",
        fixture_visibility: "visibility",
        fixture_binary: "binary",
        fixture_features: "features",
        fixture_workspace: "workspace",
        fixture_doc_tests: "doc-tests",
        fixture_warnings: "warnings",
        fixture_clippy: "clippy",
        fixture_other_answers: "other-answers",
    }

    /// `imports` is left out: it only compiles with the lints capped, which takes the
    /// built binary (ADR-0005). `tests/cli.rs` searches it.
    #[test]
    fn every_other_fixture_has_a_test() {
        assert_eq!(testutil::fixtures().len(), 21);
    }
}
