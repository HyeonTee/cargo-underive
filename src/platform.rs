//! Code that no check configuration compiles because of the platform (ADR-0012).
//!
//! A compile answers only for the code it compiled. Code under `#[cfg(windows)]` is left
//! out of a compile for Linux, and a derive that only it uses is then reported as unused.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::check::Check;
use crate::workspace::Workspace;

/// What comes after `cfg` in a `#[cfg(...)]`.
#[derive(Debug, Clone, PartialEq)]
pub enum Predicate {
    All(Vec<Predicate>),
    Any(Vec<Predicate>),
    Not(Box<Predicate>),
    /// `unix`, `test`.
    Flag(String),
    /// `target_os = "linux"`, `feature = "std"`.
    Pair(String, String),
    /// Anything that is not read.
    Other,
}

/// What a target sets, as `rustc --print cfg` lists it.
#[derive(Default)]
pub struct TargetCfg {
    flags: BTreeSet<String>,
    pairs: BTreeSet<(String, String)>,
}

/// The names that depend on the platform alone: `unix`, `windows` and everything that
/// starts with `target_`. A feature, `test` or a name the build sets are not among them,
/// and neither is `target_feature`, which the flags of a build change.
fn of_the_platform(name: &str) -> bool {
    name == "unix" || name == "windows" || (name.starts_with("target_") && name != "target_feature")
}

impl Predicate {
    /// Whether the predicate asks something of the platform.
    pub fn names_a_platform(&self) -> bool {
        match self {
            Predicate::All(parts) | Predicate::Any(parts) => {
                parts.iter().any(Predicate::names_a_platform)
            }
            Predicate::Not(part) => part.names_a_platform(),
            Predicate::Flag(name) | Predicate::Pair(name, _) => of_the_platform(name),
            Predicate::Other => false,
        }
    }

    /// Whether the predicate holds on a target, as far as the platform decides it. `None`
    /// when it depends on something else, such as a feature.
    pub fn holds(&self, target: &TargetCfg) -> Option<bool> {
        match self {
            Predicate::All(parts) => {
                let parts: Vec<Option<bool>> = parts.iter().map(|p| p.holds(target)).collect();
                if parts.contains(&Some(false)) {
                    Some(false)
                } else if parts.contains(&None) {
                    None
                } else {
                    Some(true)
                }
            }
            Predicate::Any(parts) => {
                let parts: Vec<Option<bool>> = parts.iter().map(|p| p.holds(target)).collect();
                if parts.contains(&Some(true)) {
                    Some(true)
                } else if parts.contains(&None) {
                    None
                } else {
                    Some(false)
                }
            }
            Predicate::Not(part) => part.holds(target).map(|holds| !holds),
            Predicate::Flag(name) if of_the_platform(name) => Some(target.flags.contains(name)),
            Predicate::Pair(name, value) if of_the_platform(name) => {
                Some(target.pairs.contains(&(name.clone(), value.clone())))
            }
            Predicate::Flag(_) | Predicate::Pair(..) | Predicate::Other => None,
        }
    }
}

impl TargetCfg {
    /// Reads the lines of `rustc --print cfg`: `unix` and `target_os="linux"`.
    pub fn parse(printed: &str) -> TargetCfg {
        let mut cfg = TargetCfg::default();
        for line in printed.lines().map(str::trim) {
            match line.split_once('=') {
                Some((name, value)) => {
                    cfg.pairs
                        .insert((name.to_owned(), value.trim_matches('"').to_owned()));
                }
                None if !line.is_empty() => {
                    cfg.flags.insert(line.to_owned());
                }
                None => {}
            }
        }
        cfg
    }

    /// Asks the compiler what `target` sets, or the platform it runs on without one.
    fn of(root: &Path, target: Option<&str>) -> Option<TargetCfg> {
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| OsString::from("rustc"));
        let mut command = Command::new(rustc);
        command
            .current_dir(root)
            .args(["--print", "cfg"])
            .stdin(Stdio::null());
        if let Some(target) = target {
            command.args(["--target", target]);
        }
        let output = command.output().ok()?;
        output
            .status
            .success()
            .then(|| TargetCfg::parse(&String::from_utf8_lossy(&output.stdout)))
    }
}

/// A `#[cfg(...)]` that asks something of the platform.
pub struct Site {
    pub file: PathBuf,
    /// The line of the attribute, counted from 1.
    pub line: usize,
    /// The attribute as it is written.
    pub written: String,
    pub predicate: Predicate,
}

/// The code that no check configuration compiles because of the platform.
#[derive(Default)]
pub struct LeftOut<'w> {
    /// The places to warn about.
    pub sites: Vec<&'w Site>,
    /// How many more are compiled for a target that is skipped, and so left out on purpose.
    pub on_purpose: usize,
}

/// The sites in the compiled files that hold in none of the check configurations, whatever
/// the features are. Those that can hold on one of the `skipped` targets are only counted.
/// Nothing when the compiler does not say what the platform of a configuration sets; an
/// error when it does not know a skipped target.
pub fn left_out<'w>(
    workspace: &'w Workspace,
    checks: &[Check],
    compiled: &BTreeSet<PathBuf>,
    skipped: &[String],
) -> Result<LeftOut<'w>, String> {
    let skipped = skipped
        .iter()
        .map(|target| {
            TargetCfg::of(&workspace.root, Some(target))
                .ok_or_else(|| format!("the compiler does not know the target `{target}` to skip"))
        })
        .collect::<Result<Vec<TargetCfg>, String>>()?;
    let targets: BTreeSet<Option<&str>> = checks.iter().map(|c| c.target.as_deref()).collect();
    let Some(targets) = targets
        .into_iter()
        .map(|target| TargetCfg::of(&workspace.root, target))
        .collect::<Option<Vec<TargetCfg>>>()
    else {
        return Ok(LeftOut::default());
    };
    let mut left_out = LeftOut::default();
    for site in &workspace.platform_code {
        let nowhere = |targets: &[TargetCfg]| {
            targets
                .iter()
                .all(|target| site.predicate.holds(target) == Some(false))
        };
        if !compiled.contains(&site.file) || !nowhere(&targets) {
            continue;
        }
        if nowhere(&skipped) {
            left_out.sites.push(site);
        } else {
            left_out.on_purpose += 1;
        }
    }
    Ok(left_out)
}

/// An attribute on one line.
pub fn on_one_line(written: &str) -> String {
    let line = written.split_whitespace().collect::<Vec<_>>().join(" ");
    line.replace("( ", "(")
        .replace(", )", ")")
        .replace(" )", ")")
}

/// The same, cut when it is long.
fn shortened(written: &str) -> String {
    const LONGEST: usize = 72;
    let line = on_one_line(written);
    if line.chars().count() <= LONGEST {
        return line;
    }
    let cut: String = line.chars().take(LONGEST).collect();
    format!("{cut}...")
}

/// What to do about the warning.
const ADVICE: &str = "  to check that code, name a target with `--target` or as `targets` in the `underive` \
     table of Cargo.toml;\n  to leave it out on purpose, name one with `--skip-target` or as \
     `skip-targets` there";

/// The warning for those sites: the first of each condition, three at most.
pub fn warning(sites: &[&Site], root: &Path) -> String {
    let mut shown: Vec<&Site> = Vec::new();
    for site in sites {
        if !shown.iter().any(|other| other.written == site.written) {
            shown.push(site);
        }
    }
    let places = if sites.len() == 1 {
        "place is"
    } else {
        "places are"
    };
    let mut text = format!(
        "{} {places} compiled for no platform that is checked, so a derive that only that \
         code uses is reported as unused:\n",
        sites.len()
    );
    for site in shown.iter().take(3) {
        let file = site.file.strip_prefix(root).unwrap_or(&site.file);
        text.push_str(&format!(
            "    {}:{}  {}\n",
            file.display(),
            site.line,
            shortened(&site.written)
        ));
    }
    if shown.len() > 3 {
        text.push_str(&format!("    and {} more conditions\n", shown.len() - 3));
    }
    text.push_str(ADVICE);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag(name: &str) -> Predicate {
        Predicate::Flag(name.to_owned())
    }

    fn pair(name: &str, value: &str) -> Predicate {
        Predicate::Pair(name.to_owned(), value.to_owned())
    }

    fn linux() -> TargetCfg {
        TargetCfg::parse(
            "debug_assertions\npanic=\"unwind\"\ntarget_arch=\"x86_64\"\ntarget_family=\"unix\"\n\
             target_os=\"linux\"\ntarget_pointer_width=\"64\"\nunix\n",
        )
    }

    #[test]
    fn what_a_target_sets_is_read() {
        let linux = linux();
        assert!(linux.flags.contains("unix") && !linux.flags.contains("windows"));
        assert!(linux.pairs.contains(&("target_os".into(), "linux".into())));
    }

    #[test]
    fn a_platform_decides_what_it_can() {
        let linux = linux();
        assert_eq!(flag("unix").holds(&linux), Some(true));
        assert_eq!(flag("windows").holds(&linux), Some(false));
        assert_eq!(pair("target_os", "linux").holds(&linux), Some(true));
        assert_eq!(pair("target_os", "macos").holds(&linux), Some(false));
        assert_eq!(
            pair("target_pointer_width", "32").holds(&linux),
            Some(false)
        );
        assert_eq!(
            Predicate::Not(Box::new(flag("unix"))).holds(&linux),
            Some(false)
        );
        // A feature, `test` and a name of the build are not the platform's to decide.
        assert_eq!(pair("feature", "std").holds(&linux), None);
        assert_eq!(flag("test").holds(&linux), None);
        assert_eq!(flag("miri").holds(&linux), None);
        assert_eq!(pair("target_feature", "avx2").holds(&linux), None);
        assert_eq!(Predicate::Other.holds(&linux), None);
    }

    #[test]
    fn a_condition_is_decided_when_the_platform_alone_settles_it() {
        let linux = linux();
        let feature = pair("feature", "std");
        let all = |parts: &[Predicate]| Predicate::All(parts.to_vec());
        let any = |parts: &[Predicate]| Predicate::Any(parts.to_vec());
        // The feature does not matter when the platform already says no.
        assert_eq!(
            all(&[flag("windows"), feature.clone()]).holds(&linux),
            Some(false)
        );
        assert_eq!(all(&[flag("unix"), feature.clone()]).holds(&linux), None);
        assert_eq!(
            all(&[flag("unix"), pair("target_os", "linux")]).holds(&linux),
            Some(true)
        );
        assert_eq!(any(&[flag("windows"), feature.clone()]).holds(&linux), None);
        assert_eq!(
            any(&[flag("unix"), feature.clone()]).holds(&linux),
            Some(true)
        );
        assert_eq!(
            any(&[flag("windows"), pair("target_os", "macos")]).holds(&linux),
            Some(false)
        );
        assert_eq!(all(&[]).holds(&linux), Some(true));
        assert_eq!(any(&[]).holds(&linux), Some(false));
    }

    #[test]
    fn only_a_condition_on_the_platform_is_kept() {
        assert!(flag("windows").names_a_platform());
        assert!(pair("target_arch", "wasm32").names_a_platform());
        assert!(Predicate::Not(Box::new(flag("unix"))).names_a_platform());
        assert!(Predicate::All(vec![flag("test"), flag("windows")]).names_a_platform());
        assert!(!flag("test").names_a_platform());
        assert!(!pair("target_feature", "avx2").names_a_platform());
        assert!(!pair("feature", "std").names_a_platform());
        assert!(!Predicate::Other.names_a_platform());
    }

    #[test]
    fn the_warning_shows_each_condition_once() {
        let site = |file: &str, line: usize, written: &str| Site {
            file: file.into(),
            line,
            written: written.to_owned(),
            predicate: Predicate::Other,
        };
        let one = [site("/w/src/sys.rs", 12, "#[cfg(windows)]")];
        assert_eq!(
            warning(&one.iter().collect::<Vec<_>>(), Path::new("/w")),
            "1 place is compiled for no platform that is checked, so a derive that only that \
             code uses is reported as unused:\n    src/sys.rs:12  #[cfg(windows)]\n  to check \
             that code, name a target with `--target` or as `targets` in the `underive` table \
             of Cargo.toml;\n  to leave it out on purpose, name one with `--skip-target` or as \
             `skip-targets` there"
        );
        let many = [
            site("/w/src/a.rs", 1, "#[cfg(windows)]"),
            site("/w/src/a.rs", 9, "#[cfg(windows)]"),
            site("/w/src/b.rs", 2, "#[cfg(target_os = \"linux\")]"),
            site("/w/src/c.rs", 3, "#[cfg(target_arch = \"wasm32\")]"),
            site("/w/src/d.rs", 4, "#[cfg(not(unix))]"),
            site("/w/src/e.rs", 5, "#[cfg(target_env = \"musl\")]"),
        ];
        let text = warning(&many.iter().collect::<Vec<_>>(), Path::new("/w"));
        assert!(
            text.starts_with("6 places are compiled for no platform"),
            "{text}"
        );
        assert_eq!(text.matches("#[cfg(windows)]").count(), 1, "{text}");
        assert!(text.contains("    and 2 more conditions\n"), "{text}");
        assert!(!text.contains("src/d.rs"), "{text}");
    }

    #[test]
    fn an_attribute_over_several_lines_is_shown_on_one() {
        assert_eq!(on_one_line("#[cfg(windows)]"), "#[cfg(windows)]");
        assert_eq!(
            on_one_line("#[cfg(all(\n    not(windows),\n    feature = \"jemalloc\",\n))]"),
            "#[cfg(all(not(windows), feature = \"jemalloc\"))]"
        );
        let long = format!("#[cfg(any({}))]", ["target_os = \"freebsd\""; 6].join(", "));
        assert_eq!(on_one_line(&long), long);
        let shown = shortened(&long);
        assert_eq!(shown.chars().count(), 75, "{shown}");
        assert!(shown.ends_with("..."), "{shown}");
    }
}
