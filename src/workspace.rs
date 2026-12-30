//! The source files of a Cargo workspace, the candidates in them, and the edits on disk.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::attribute;
use crate::platform::Site;
use crate::select::Settings;

use crate::check::{Check, CheckError, Diagnostic, DocTests, Outcome, Source};
use crate::edit::{self, DeriveRef};
use crate::files::{self, Files, FilesError, Restored};
use crate::scan::{self, Condition, Trait, TypeDecl};

/// The path with links resolved, as `std::fs::canonicalize` gives it, but on Windows without
/// the `\\?\` prefix where the path does not need it. cargo and the compiler print paths
/// without the prefix, and a process cannot be started in a directory named with it.
pub fn resolved(path: &Path) -> std::io::Result<PathBuf> {
    let full = path.canonicalize()?;
    if cfg!(windows)
        && let Some(text) = full.to_str()
        && let Some(plain) = text.strip_prefix(r"\\?\")
        && plain.as_bytes().get(1) == Some(&b':')
    {
        return Ok(PathBuf::from(plain));
    }
    Ok(full)
}

/// One derive in the workspace: a file, by its index in [`Workspace::files`], and the
/// derive in that file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeriveId {
    pub file: usize,
    pub at: DeriveRef,
}

/// A derive that may be removed (see the glossary).
#[derive(Debug)]
pub struct Candidate {
    pub id: DeriveId,
    pub type_name: String,
    pub tr: Trait,
    pub file: PathBuf,
    /// The line of the derive attribute.
    pub line: usize,
    /// On a `pub` type in a file of a library target, so that a doc test can use it
    /// (ADR-0007). A doc test is a crate of its own and sees a library as any other crate
    /// does.
    pub in_reach_of_doc_tests: bool,
}

/// A source file that has at least one derive attribute on a type.
pub struct SourceFile {
    /// Absolute, with links resolved.
    pub path: PathBuf,
    pub source: String,
    pub types: Vec<TypeDecl>,
    /// The file belongs to a closed crate (ADR-0003): one with `publish = false`, or a
    /// package without a library target.
    pub closed: bool,
    /// The `Cargo.toml` of the package the file belongs to, with links resolved.
    pub manifest: PathBuf,
    /// The name of that package.
    pub package: String,
}

pub struct Workspace {
    /// The directory of the workspace's `Cargo.toml`, with links resolved.
    pub root: PathBuf,
    /// A member declares features, so there is more than one way to compile the workspace.
    pub has_features: bool,
    /// The names of the members.
    pub packages: BTreeSet<String>,
    pub files: Vec<SourceFile>,
    /// The `.rs` files that could not be read or parsed, each with the reason. Their
    /// derives are not looked at.
    pub skipped: Vec<(PathBuf, String)>,
    /// The `underive` table of `Cargo.toml`, with the name of the table it is in
    /// (ADR-0009).
    pub settings: Option<(&'static str, Settings)>,
    /// The keep comments that do nothing as they are written, and the `underive` tables
    /// that are not read: where, and why.
    pub stray: Vec<(String, String)>,
    /// Every `#[cfg(...)]` in the source that asks something of the platform (ADR-0012).
    pub platform_code: Vec<Site>,
    /// For each type that has type parameters with defaults, the names of the types in
    /// them. The types of the workspace are told apart by name alone here.
    pub defaults: BTreeMap<String, BTreeSet<String>>,
    /// The names of the types that implement `Deref` (ADR-0014).
    pub derefs: BTreeSet<String>,
    /// The members whose public types are left alone although they are not published,
    /// since a package outside the workspace uses them (ADR-0003).
    pub used_outside: Vec<UsedOutside>,
}

/// A member that a package outside the workspace depends on, by a path.
pub struct UsedOutside {
    pub member: String,
    /// The `Cargo.toml` of the package outside.
    pub by: PathBuf,
}

/// Why a derive is left alone that would be a candidate otherwise (ADR-0003, ADR-0014).
#[derive(PartialEq)]
pub enum LeftAlone {
    /// The type is `pub` in a library of a crate that is not closed, so code that is not in
    /// the workspace may use the derive (ADR-0003).
    Public,
    /// The type implements `Deref`, and a method of the trait would be looked up in the
    /// type it derefs to.
    Deref,
    /// Another macro on the type may read the `#[serde(...)]` attributes that go with it.
    SerdeAttributes,
}

#[derive(Debug)]
pub enum WorkspaceError {
    /// `cargo metadata` could not be started or failed.
    Metadata(String),
    Io(PathBuf, std::io::Error),
    /// The `underive` table of this name in `Cargo.toml` cannot be read.
    Settings(&'static str, String),
}

impl std::fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WorkspaceError::Metadata(why) => write!(f, "cargo metadata failed: {why}"),
            WorkspaceError::Io(path, e) => write!(f, "{}: {e}", path.display()),
            WorkspaceError::Settings(table, why) => write!(f, "[{table}] in Cargo.toml: {why}"),
        }
    }
}

impl std::error::Error for WorkspaceError {}

#[derive(Deserialize)]
struct Metadata {
    workspace_root: PathBuf,
    target_directory: PathBuf,
    packages: Vec<Package>,
    /// `[workspace.metadata]`, `null` without one.
    #[serde(default)]
    metadata: serde_json::Value,
}

/// Where the settings of a workspace are, and of a package that is not in one.
const WORKSPACE_TABLE: &str = "workspace.metadata.underive";
const PACKAGE_TABLE: &str = "package.metadata.underive";

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: PathBuf,
    /// `null` when the crate can be published anywhere, `[]` for `publish = false`.
    publish: Option<Vec<String>>,
    #[serde(default)]
    targets: Vec<Target>,
    #[serde(default)]
    features: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    dependencies: Vec<Dependency>,
    /// `[package.metadata]`, `null` without one.
    #[serde(default)]
    metadata: serde_json::Value,
}

#[derive(Deserialize)]
struct Dependency {
    /// `dev` or `build`, and `null` for the others.
    kind: Option<String>,
    /// The directory of the package, for a dependency by path.
    path: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Target {
    /// `lib`, `bin`, `test`, `example`, `proc-macro` and so on.
    kind: Vec<String>,
}

impl Package {
    /// Nothing outside the workspace can use the types of this package (ADR-0003).
    fn closed(&self) -> bool {
        // Other crates can only depend on a library.
        self.unpublished() || (!self.targets.is_empty() && !self.has_library())
    }

    fn unpublished(&self) -> bool {
        self.publish.as_ref().is_some_and(|to| to.is_empty())
    }

    fn has_library(&self) -> bool {
        let mut kinds = self.targets.iter().flat_map(|target| &target.kind);
        kinds.any(|kind| crate::check::is_library_kind(kind))
    }
}

/// Where a workspace is, before its source files are read.
pub struct Location {
    /// The directory of the workspace's `Cargo.toml`, with links resolved.
    pub root: PathBuf,
    /// The directories of the members that are not under the root, with links resolved.
    pub outside: Vec<PathBuf>,
    /// Where a run keeps the original source files while it edits them (ADR-0013).
    pub journal_dir: PathBuf,
    metadata: Metadata,
}

impl Metadata {
    /// Asks cargo about the workspace that `dir` is in, or the one of `manifest`.
    fn of(dir: &Path, manifest: Option<&Path>) -> Result<Metadata, WorkspaceError> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
        let mut command = Command::new(cargo);
        command
            .current_dir(dir)
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .stdin(Stdio::null());
        if let Some(manifest) = manifest {
            command.arg("--manifest-path").arg(manifest);
        }
        let output = command
            .output()
            .map_err(|e| WorkspaceError::Metadata(e.to_string()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(WorkspaceError::Metadata(stderr.trim().to_owned()));
        }
        serde_json::from_slice(&output.stdout).map_err(|e| WorkspaceError::Metadata(e.to_string()))
    }
}

/// The `Cargo.toml` files under `dir` that may name a package outside their own directory.
/// Build output, hidden directories and links are not followed.
fn manifests_that_reach_out(dir: &Path, out: &mut BTreeSet<PathBuf>) {
    // A directory that cannot be read has nothing to say.
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if name != "target" && name != "node_modules" && !name.starts_with('.') {
                manifests_that_reach_out(&entry.path(), out);
            }
        } else if name == "Cargo.toml"
            && let Ok(text) = std::fs::read_to_string(entry.path())
            && text
                .lines()
                .any(|line| line.contains("path") && line.contains(".."))
        {
            out.insert(entry.path());
        }
    }
}

impl Location {
    /// The members that a package outside the workspace can use, each with that package:
    /// the ones it depends on by a path, and the members those depend on in turn, since
    /// their types can show in the API. Such a package is an `exclude`d one, or has a
    /// workspace of its own, as `cargo fuzz` makes it.
    ///
    /// Only packages under the directories of this workspace are found.
    fn used_outside(&self) -> Result<BTreeMap<PathBuf, UsedOutside>, WorkspaceError> {
        let mut used: BTreeMap<PathBuf, UsedOutside> = BTreeMap::new();
        // Nothing to find out where no member is closed and a library.
        let packages = &self.metadata.packages;
        if !packages.iter().any(|p| p.unpublished() && p.has_library()) {
            return Ok(used);
        }
        let mut members: BTreeMap<PathBuf, &Package> = BTreeMap::new();
        for package in packages {
            members.insert(resolve(&package.manifest_path)?, package);
        }
        let mut manifests = BTreeSet::new();
        manifests_that_reach_out(&self.root, &mut manifests);
        for dir in &self.outside {
            manifests_that_reach_out(dir, &mut manifests);
        }
        let mut asked: BTreeSet<PathBuf> = BTreeSet::new();
        for manifest in manifests {
            if members.contains_key(&manifest) || asked.contains(&manifest) {
                continue;
            }
            // A package that cargo cannot read does not compile, and so uses nothing.
            let Ok(metadata) = Metadata::of(&self.root, Some(&manifest)) else {
                continue;
            };
            for package in &metadata.packages {
                let Ok(by) = resolved(&package.manifest_path) else {
                    continue;
                };
                asked.insert(by.clone());
                if members.contains_key(&by) {
                    continue;
                }
                let mut next: Vec<&Dependency> = package.dependencies.iter().collect();
                while let Some(dependency) = next.pop() {
                    let Some(path) = &dependency.path else {
                        continue;
                    };
                    let Ok(path) = resolved(&path.join("Cargo.toml")) else {
                        continue;
                    };
                    if let Some(member) = members.get(&path)
                        && !used.contains_key(&path)
                    {
                        let member_of = UsedOutside {
                            member: member.name.clone(),
                            by: by.clone(),
                        };
                        used.insert(path, member_of);
                        let not_dev = |d: &&Dependency| d.kind.as_deref() != Some("dev");
                        next.extend(member.dependencies.iter().filter(not_dev));
                    }
                }
            }
        }
        Ok(used)
    }

    /// Finds the workspace that `dir` is in.
    pub fn find(dir: &Path) -> Result<Location, WorkspaceError> {
        let metadata = Metadata::of(dir, None)?;
        let root = resolve(&metadata.workspace_root)?;
        let mut outside: Vec<PathBuf> = Vec::new();
        for package in &metadata.packages {
            let package_dir = package.manifest_path.parent().unwrap_or(Path::new("."));
            let package_dir = resolve(package_dir)?;
            if !package_dir.starts_with(&root) {
                outside.push(package_dir);
            }
        }
        Ok(Location {
            journal_dir: files::journal_dir(&metadata.target_directory, &root),
            root,
            outside,
            metadata,
        })
    }
}

fn resolve(path: &Path) -> Result<PathBuf, WorkspaceError> {
    resolved(path).map_err(|e| WorkspaceError::Io(path.to_path_buf(), e))
}

impl Workspace {
    /// Finds the workspace that `dir` is in and reads it.
    #[cfg(test)]
    pub fn load(dir: &Path) -> Result<Workspace, WorkspaceError> {
        Workspace::read(Location::find(dir)?)
    }

    /// Reads the workspace: every `.rs` file under each member's directory.
    pub fn read(location: Location) -> Result<Workspace, WorkspaceError> {
        let mut outside = location.used_outside()?;
        let mut used_outside = Vec::new();
        let Location { root, metadata, .. } = location;
        let mut found: BTreeMap<PathBuf, (bool, &Package)> = BTreeMap::new();
        for package in &metadata.packages {
            let manifest = resolve(&package.manifest_path)?;
            let mut closed = package.closed();
            if closed && let Some(used) = outside.remove(&manifest) {
                closed = false;
                used_outside.push(used);
            }
            let package_dir = package.manifest_path.parent().unwrap_or(Path::new("."));
            let mut paths = Vec::new();
            rust_files(&resolve(package_dir)?, true, &mut paths)?;
            for path in paths {
                found.entry(path).or_insert((closed, package));
            }
        }

        // The settings are the workspace's. A package's own are read only when its
        // `Cargo.toml` is the workspace's as well.
        let mut stray = Vec::new();
        let mut tables = Vec::new();
        if let Some(table) = metadata.metadata.get("underive") {
            tables.push((WORKSPACE_TABLE, table));
        }
        for package in &metadata.packages {
            let Some(table) = package.metadata.get("underive") else {
                continue;
            };
            let manifest = resolve(&package.manifest_path)?;
            if manifest.parent() == Some(root.as_path()) && tables.is_empty() {
                tables.push((PACKAGE_TABLE, table));
            } else {
                let manifest = manifest.strip_prefix(&root).unwrap_or(&manifest);
                stray.push((
                    manifest.display().to_string(),
                    format!(
                        "[{PACKAGE_TABLE}] is not read; the settings of a workspace are in \
                         [{WORKSPACE_TABLE}]"
                    ),
                ));
            }
        }
        let settings = match tables.first() {
            Some(&(name, table)) => {
                let settings = serde_json::from_value::<Settings>(table.clone())
                    .map_err(|e| WorkspaceError::Settings(name, e.to_string()))?;
                Some((name, settings))
            }
            None => None,
        };

        let mut files = Vec::new();
        let mut skipped = Vec::new();
        let mut platform_code = Vec::new();
        let mut defaults: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut derefs = BTreeSet::new();
        for (path, (closed, package)) in found {
            let source = match std::fs::read_to_string(&path) {
                Ok(source) => source,
                Err(e) => {
                    skipped.push((path, e.to_string()));
                    continue;
                }
            };
            let scanned = match scan::scan_file(&source) {
                Ok(scanned) => scanned,
                Err(e) => {
                    skipped.push((path, e.to_string()));
                    continue;
                }
            };
            for (line, why) in scanned.stray {
                let file = path.strip_prefix(&root).unwrap_or(&path);
                stray.push((format!("{}:{line}", file.display()), why));
            }
            for (name, names) in scanned.defaults {
                defaults.entry(name).or_default().extend(names);
            }
            derefs.extend(scanned.derefs);
            for (line, written, predicate) in scanned.platform_cfgs {
                platform_code.push(Site {
                    file: path.clone(),
                    line,
                    written,
                    predicate,
                });
            }
            if !scanned.types.is_empty() {
                files.push(SourceFile {
                    path,
                    source,
                    types: scanned.types,
                    closed,
                    manifest: resolve(&package.manifest_path)?,
                    package: package.name.clone(),
                });
            }
        }
        Ok(Workspace {
            root,
            has_features: metadata.packages.iter().any(|p| !p.features.is_empty()),
            packages: metadata.packages.iter().map(|p| p.name.clone()).collect(),
            files,
            skipped,
            settings,
            stray,
            platform_code,
            defaults,
            derefs,
            used_outside,
        })
    }

    /// The packages whose derives a run checks: the ones in `asked`, or every member when
    /// none is asked for (ADR-0015).
    pub fn checked_packages(&self, asked: &[String]) -> Result<BTreeSet<&str>, String> {
        let members = || self.packages.iter().map(String::as_str);
        if asked.is_empty() {
            return Ok(members().collect());
        }
        let find = |name: &String| {
            members().find(|member| member == name).ok_or_else(|| {
                let members: Vec<&str> = members().collect();
                format!(
                    "`{name}` is not a package of this workspace; those are {}",
                    members.join(", ")
                )
            })
        };
        asked.iter().map(find).collect()
    }

    /// The name of the package that the derive is in.
    pub fn package_of(&self, candidate: &Candidate) -> &str {
        &self.files[candidate.id.file].package
    }

    /// How many handled derives of these packages a keep comment asks to stay.
    pub fn kept_by_comment(&self, packages: &BTreeSet<&str>) -> usize {
        let files = self.files.iter();
        let files = files.filter(|file| packages.contains(file.package.as_str()));
        files
            .flat_map(|file| &file.types)
            .flat_map(|decl| &decl.derive_attrs)
            .flat_map(|attr| &attr.traits)
            .filter(|derived| derived.kept && derived.handled.is_some())
            .count()
    }

    /// The candidates, in the order of the files and of the source.
    ///
    /// A derive is a candidate when its trait is handled, no keep comment asks for it to
    /// stay, the compiles of the unchanged workspace are known to have seen it, nothing
    /// outside the workspace can use it, and a compile without it can tell whether it is
    /// used ([`LeftAlone`]). The traits that a run leaves out are taken from these
    /// afterwards (ADR-0009), and so are the packages that it does (ADR-0015).
    pub fn candidates(&self, seen: &Seen) -> Vec<Candidate> {
        let examined = self.examine(seen).into_iter();
        examined
            .filter_map(|(candidate, left_alone)| left_alone.is_none().then_some(candidate))
            .collect()
    }

    /// The derives that would be candidates if a compile could tell for certain whether they
    /// are used, each with why it cannot.
    pub fn left_alone(&self, seen: &Seen) -> Vec<(Candidate, LeftAlone)> {
        let examined = self.examine(seen).into_iter();
        examined
            .filter_map(|(candidate, left_alone)| Some((candidate, left_alone?)))
            .collect()
    }

    fn examine(&self, seen: &Seen) -> Vec<(Candidate, Option<LeftAlone>)> {
        let mut examined = Vec::new();
        for (file_index, file) in self.files.iter().enumerate() {
            if !seen.compiled.contains(&file.path) {
                continue;
            }
            for (ty, decl) in file.types.iter().enumerate() {
                let was_seen = match decl.condition {
                    Condition::Always => true,
                    Condition::Features => seen.all_features,
                    Condition::Other => false,
                };
                // A file that is in no library target has no users outside its package.
                let in_library = seen.in_libraries.contains(&file.path);
                let closed = file.closed || !in_library;
                if !was_seen {
                    continue;
                }
                for (attr, derive_attr) in decl.derive_attrs.iter().enumerate() {
                    for (tr, derived) in derive_attr.traits.iter().enumerate() {
                        if let Some(handled) = derived.handled
                            && !derived.kept
                        {
                            let of_serde = matches!(handled, Trait::Serialize | Trait::Deserialize);
                            let left_alone = if decl.public && !closed {
                                Some(LeftAlone::Public)
                            } else if decl.shares_serde && of_serde {
                                Some(LeftAlone::SerdeAttributes)
                            } else if handled.has_a_method() && self.derefs.contains(&decl.name) {
                                Some(LeftAlone::Deref)
                            } else {
                                None
                            };
                            let candidate = Candidate {
                                id: DeriveId {
                                    file: file_index,
                                    at: DeriveRef { ty, attr, tr },
                                },
                                type_name: decl.name.clone(),
                                tr: handled,
                                file: file.path.clone(),
                                line: derive_attr.line,
                                in_reach_of_doc_tests: decl.public && in_library,
                            };
                            examined.push((candidate, left_alone));
                        }
                    }
                }
            }
        }
        examined
    }
}

/// What the compiles of the unchanged workspace are known to have looked at.
#[derive(Debug, Default)]
pub struct Seen {
    /// The files that went into a target in at least one check configuration
    /// ([`Outcome::compiled`]).
    pub compiled: BTreeSet<PathBuf>,
    /// The files that went into a library target in at least one check configuration
    /// ([`Outcome::in_libraries`]).
    pub in_libraries: BTreeSet<PathBuf>,
    /// One of the check configurations had every feature on, so it compiled the code
    /// whose only condition is a feature.
    pub all_features: bool,
}

/// Collects the `.rs` files under `dir`. A directory with its own `Cargo.toml` is another
/// package, and build output and hidden directories hold no source of this one.
fn rust_files(dir: &Path, top: bool, out: &mut Vec<PathBuf>) -> Result<(), WorkspaceError> {
    if !top && dir.join("Cargo.toml").exists() {
        return Ok(());
    }
    let io = |e| WorkspaceError::Io(dir.to_path_buf(), e);
    for entry in std::fs::read_dir(dir).map_err(io)? {
        let path = entry.map_err(io)?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if name != "target" && !name.starts_with('.') {
                rust_files(&path, false, out)?;
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Adds to each warning the type whose `impl` block it is in, and the type whose derive
/// attribute it is on, as notes the attribution reads ([`attribute::IN_AN_IMPL_OF`],
/// [`attribute::ON_A_DERIVE_OF`]). A lint on a method names the method, one on a derive
/// names the trait, and the derive either is about is one of that type's. The files are
/// read as they are now, with the derives of this round removed, since that is what the
/// lines of the warnings count in.
fn say_where(warnings: &mut [Diagnostic]) {
    let mut sources: BTreeMap<PathBuf, Option<String>> = BTreeMap::new();
    for warning in warnings {
        let Some(span) = warning.spans.iter().find(|span| span.is_primary) else {
            continue;
        };
        let source = sources
            .entry(span.file_name.clone())
            .or_insert_with(|| std::fs::read_to_string(&span.file_name).ok());
        let Some(source) = source.as_deref() else {
            continue;
        };
        let line = span.line_start;
        let notes = [
            (attribute::IN_AN_IMPL_OF, scan::impl_type_at(source, line)),
            (
                attribute::ON_A_DERIVE_OF,
                scan::derive_type_at(source, line),
            ),
        ];
        for (start, name) in notes {
            if let Some(name) = name {
                warning.children.push(Diagnostic {
                    message: format!("{start}{name}`"),
                    code: None,
                    level: "note".to_owned(),
                    spans: Vec::new(),
                    children: Vec::new(),
                });
            }
        }
    }
}

/// Something that can say whether the workspace compiles without a set of derives.
pub trait Build {
    fn build(&mut self, removed: &BTreeSet<DeriveId>) -> Result<Outcome, BuildError>;
}

#[derive(Debug)]
pub enum BuildError {
    Check(CheckError),
    /// A source file could not be edited.
    Files(FilesError),
    /// cargo took a package from its cache although its source had just been edited.
    Stale(PathBuf),
    /// The user asked to stop.
    Interrupted,
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BuildError::Check(e) => e.fmt(f),
            BuildError::Files(e) => e.fmt(f),
            BuildError::Stale(manifest) => write!(
                f,
                "cargo did not rebuild {} after its source was edited, so its answer cannot be trusted",
                manifest.display()
            ),
            BuildError::Interrupted => write!(f, "interrupted"),
        }
    }
}

impl std::error::Error for BuildError {}

impl From<FilesError> for BuildError {
    fn from(e: FilesError) -> Self {
        BuildError::Files(e)
    }
}

/// Compiles after source files were written. `edited` has each written file with the
/// manifest of its package.
///
/// cargo decides by modification time whether a file changed. On a file system that keeps
/// whole seconds, an edit right after a compile can look older than it is, and cargo would
/// then answer for the source as it was before the edit. So when cargo says it took one of
/// the packages from its cache, `touch` writes the files again a second later, and a second
/// such answer is an error.
///
/// A file that this configuration does not compile is no reason to expect a rebuild: with
/// a feature off, cargo is right to take the package from its cache.
pub fn run_after_edit(
    check: &Check,
    edited: &[(&PathBuf, &PathBuf)],
    touch: &mut dyn FnMut() -> Result<(), BuildError>,
) -> Result<Outcome, BuildError> {
    let manifests: BTreeSet<&PathBuf> = edited
        .iter()
        .filter(|(file, _)| check.sources.as_ref().is_none_or(|s| s.contains(*file)))
        .map(|(_, manifest)| *manifest)
        .collect();
    // A package with an error is never taken from the cache.
    let stale = |outcome: &Outcome| {
        let from_cache = |manifest: &&&PathBuf| !outcome.rebuilt.contains(**manifest);
        manifests
            .iter()
            .find(from_cache)
            .filter(|_| outcome.success)
            .map(|m| (*m).clone())
    };
    let outcome = check.run().map_err(BuildError::Check)?;
    if stale(&outcome).is_none() {
        return Ok(outcome);
    }
    std::thread::sleep(std::time::Duration::from_millis(1100));
    touch()?;
    let outcome = check.run().map_err(BuildError::Check)?;
    match stale(&outcome) {
        None => Ok(outcome),
        Some(manifest) => Err(BuildError::Stale(manifest)),
    }
}

/// [`run_after_edit`] in each check configuration. The result is the first compile that
/// fails, or the last one when all succeed.
///
/// The first configuration that fails ends it: its errors are enough to go on, and the next
/// round compiles every configuration again anyway.
pub fn run_all_after_edit(
    checks: &[Check],
    edited: &[(&PathBuf, &PathBuf)],
    touch: &mut dyn FnMut() -> Result<(), BuildError>,
) -> Result<Outcome, BuildError> {
    let mut last = None;
    for check in checks {
        let outcome = run_after_edit(check, edited, touch)?;
        if !outcome.success {
            return Ok(outcome);
        }
        last = Some(outcome);
    }
    Ok(last.expect("there is a check configuration"))
}

/// The workspace's files on disk (ADR-0004). It writes them with derives removed and
/// compiles. The [`Files`] put the original content back.
pub struct Tree<'w> {
    workspace: &'w Workspace,
    files: &'w mut Files,
    /// The check configurations. The workspace compiles when it does in each of them.
    checks: Vec<Check>,
    /// The doc tests, when the search has to compile them too.
    doc_tests: Option<DocTestBuild>,
}

/// How the doc tests of the unchanged workspace compiled, in the check configurations that
/// compile them: the ones for the platform cargo runs on.
pub struct DocBaseline {
    /// Each configuration with the summary lines its doc tests gave
    /// ([`DocTests::results`]).
    pub checks: Vec<(Check, Vec<String>)>,
    /// The platform they are compiled for.
    pub host: Option<String>,
    /// When the last of them ended.
    pub ended: std::time::Instant,
}

/// What a [`Tree`] keeps to compile the doc tests (ADR-0007).
struct DocTestBuild {
    baseline: DocBaseline,
    /// The candidates a doc test can use. The doc tests are compiled only when one of
    /// them is removed.
    in_reach: BTreeSet<DeriveId>,
    /// The files that were written since the doc tests were last compiled.
    written: BTreeSet<usize>,
}

impl<'w> Tree<'w> {
    pub fn new(workspace: &'w Workspace, checks: Vec<Check>, files: &'w mut Files) -> Self {
        assert!(!checks.is_empty(), "a tree needs a check configuration");
        Tree {
            workspace,
            files,
            checks,
            doc_tests: None,
        }
    }

    /// Makes [`Build::build`] compile the doc tests as well, whenever everything else
    /// compiles without one of the `candidates` that a doc test can use.
    pub fn with_doc_tests(mut self, baseline: DocBaseline, candidates: &[Candidate]) -> Self {
        self.doc_tests = Some(DocTestBuild {
            baseline,
            in_reach: candidates
                .iter()
                .filter(|c| c.in_reach_of_doc_tests)
                .map(|c| c.id)
                .collect(),
            written: BTreeSet::new(),
        });
        self
    }

    /// Compiles the doc tests in each of their configurations, and returns the errors of
    /// the first one that fails. `None` when they compile as they did at the start.
    fn doc_test_errors(&mut self) -> Result<Option<Vec<Diagnostic>>, BuildError> {
        let Some(mut doc_tests) = self.doc_tests.take() else {
            return Ok(None);
        };
        // cargo builds the libraries for the doc tests on its own schedule, and decides by
        // modification time what to build again. A file that was written within the same
        // second as the last build ended can look unchanged, so every file written since
        // is written once more, at a time that is later for sure.
        let since = doc_tests.baseline.ended.elapsed();
        let tick = std::time::Duration::from_millis(1100);
        if since < tick {
            std::thread::sleep(tick - since);
        }
        let written: Vec<usize> = std::mem::take(&mut doc_tests.written).into_iter().collect();
        let mut failure = self.touch(&written).map(|()| None);
        if failure.is_ok() {
            for (check, expected) in &doc_tests.baseline.checks {
                let host = doc_tests.baseline.host.as_deref();
                match check.doc_tests(host) {
                    Err(e) => failure = Err(BuildError::Check(e)),
                    Ok(DocTests { errors, .. }) if !errors.is_empty() => failure = Ok(Some(errors)),
                    // No error was read, but the doc tests did not end as they did at the
                    // start: one that used to be compiled may not have been.
                    Ok(DocTests { results, .. }) if results != *expected => {
                        failure = Ok(Some(vec![Diagnostic {
                            message: "the doc tests did not end as they did before".to_owned(),
                            code: None,
                            level: "error".to_owned(),
                            spans: Vec::new(),
                            children: Vec::new(),
                        }]));
                    }
                    Ok(_) => continue,
                }
                break;
            }
        }
        doc_tests.baseline.ended = std::time::Instant::now();
        self.doc_tests = Some(doc_tests);
        failure
    }

    /// Makes the files on disk the original ones without the derives in `removed`, and
    /// returns the indexes of the files it wrote. A file that already has the right content
    /// is not written, so cargo does not rebuild it.
    pub fn write(&mut self, removed: &BTreeSet<DeriveId>) -> Result<Vec<usize>, BuildError> {
        let mut by_file: BTreeMap<usize, BTreeSet<DeriveRef>> = BTreeMap::new();
        for id in removed {
            by_file.entry(id.file).or_default().insert(id.at);
        }
        let mut written = Vec::new();
        let mut changes = BTreeMap::new();
        for (index, file) in self.workspace.files.iter().enumerate() {
            let wanted = match by_file.get(&index) {
                Some(refs) => edit::remove(&file.source, &file.types, refs),
                None => file.source.clone(),
            };
            if wanted != self.files.current(&file.path).unwrap_or(&file.source) {
                self.files.hold(&file.path, &file.source);
                changes.insert(file.path.clone(), wanted);
                written.push(index);
            }
        }
        self.files.write(&changes)?;
        Ok(written)
    }

    /// Writes the current content of the given files again, which gives them a new
    /// modification time.
    fn touch(&mut self, files: &[usize]) -> Result<(), BuildError> {
        let paths: Vec<&PathBuf> = files
            .iter()
            .map(|&index| &self.workspace.files[index].path)
            .collect();
        Ok(self.files.touch(&paths)?)
    }

    /// Writes the original content back, but not over what somebody else has changed.
    pub fn restore(&mut self) -> Restored {
        self.files.restore()
    }
}

impl Build for Tree<'_> {
    fn build(&mut self, removed: &BTreeSet<DeriveId>) -> Result<Outcome, BuildError> {
        let written = self.write(removed)?;
        let files = &self.workspace.files;
        let edited: Vec<(&PathBuf, &PathBuf)> = written
            .iter()
            .map(|&index| (&files[index].path, &files[index].manifest))
            .collect();
        // As `run_all_after_edit`, and a configuration also fails when it compiles with a
        // warning that the unchanged workspace does not have (ADR-0008).
        let mut last = None;
        for check in self.checks.clone() {
            let mut outcome = run_after_edit(&check, &edited, &mut || self.touch(&written))?;
            if !outcome.success {
                return Ok(outcome);
            }
            let mut new = check.new_warnings(&outcome);
            if !new.is_empty() {
                say_where(&mut new);
                outcome.success = false;
                outcome.errors = new;
                outcome.errors_from = Source::NewWarnings;
                return Ok(outcome);
            }
            last = Some(outcome);
        }
        let mut outcome = last.expect("there is a check configuration");
        let in_reach = match &mut self.doc_tests {
            Some(doc_tests) => {
                doc_tests.written.extend(&written);
                removed.iter().any(|id| doc_tests.in_reach.contains(id))
            }
            None => false,
        };
        // `cargo check` does not compile doc tests. They cost a build of the libraries, so
        // they come last, and only when a derive they can use is removed.
        if outcome.success
            && in_reach
            && let Some(errors) = self.doc_test_errors()?
        {
            outcome.success = false;
            outcome.errors = errors;
            outcome.errors_from = Source::DocTests;
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    fn names(candidates: &[Candidate]) -> Vec<String> {
        candidates
            .iter()
            .map(|c| format!("{} {}", c.type_name, c.tr.name()))
            .collect()
    }

    fn all_files(workspace: &Workspace) -> Seen {
        Seen {
            compiled: workspace.files.iter().map(|f| f.path.clone()).collect(),
            in_libraries: workspace.files.iter().map(|f| f.path.clone()).collect(),
            all_features: false,
        }
    }

    #[test]
    fn the_members_of_a_workspace_are_read_with_their_publish_setting() {
        let fixture = testutil::fixture("workspace");
        let workspace = Workspace::load(&fixture).unwrap();
        assert_eq!(workspace.root, resolved(&fixture).unwrap());
        assert!(workspace.skipped.is_empty());
        let files: Vec<(String, bool)> = workspace
            .files
            .iter()
            .map(|f| {
                let relative = f.path.strip_prefix(&workspace.root).unwrap();
                (testutil::slashes(relative), f.closed)
            })
            .collect();
        assert_eq!(
            files,
            [
                ("app/src/main.rs".to_owned(), true),
                ("core/src/lib.rs".to_owned(), false),
                ("shared/src/lib.rs".to_owned(), true),
            ]
        );
    }

    #[test]
    fn loading_from_a_member_finds_the_whole_workspace() {
        let workspace = Workspace::load(&testutil::fixture("workspace").join("app")).unwrap();
        assert_eq!(workspace.files.len(), 3);
    }

    #[test]
    fn a_public_type_is_a_candidate_only_in_a_closed_crate() {
        let workspace = Workspace::load(&testutil::fixture("visibility")).unwrap();
        let candidates = workspace.candidates(&all_files(&workspace));
        assert!(!candidates.is_empty());
        let file = &workspace.files[0];
        assert!(!file.closed);
        for candidate in &candidates {
            assert!(!file.types[candidate.id.at.ty].public, "{candidate:?}");
        }
        let public_derives = file.types.iter().filter(|t| t.public).count();
        assert!(
            public_derives > 0,
            "the fixture has public types to leave out"
        );
    }

    #[test]
    fn the_formatting_fixture_and_its_fixed_tree_are_not_mixed() {
        // `fixed/` has no manifest of its own, so its file is read as a source file. It is
        // not part of any target, which is what keeps it out of the candidates.
        let workspace = Workspace::load(&testutil::fixture("formatting")).unwrap();
        let lib = workspace.root.join("src/lib.rs");
        let candidates = workspace.candidates(&Seen {
            compiled: BTreeSet::from([lib.clone()]),
            in_libraries: BTreeSet::from([lib.clone()]),
            all_features: false,
        });
        assert!(!candidates.is_empty());
        assert!(candidates.iter().all(|c| c.file == lib));
    }

    #[test]
    fn a_file_that_was_not_compiled_has_no_candidates() {
        let workspace = Workspace::load(&testutil::fixture("basic")).unwrap();
        assert!(workspace.candidates(&Seen::default()).is_empty());
        assert!(!workspace.candidates(&all_files(&workspace)).is_empty());
    }

    #[test]
    fn a_conditional_type_and_an_unhandled_trait_are_not_candidates() {
        let copy = testutil::copy_of("basic", "workspace-conditional");
        std::fs::write(
            copy.join("src/lib.rs"),
            "#[derive(Clone, thiserror::Error)] pub struct Plain;\n\
             #[cfg(feature = \"x\")] #[derive(Clone)] pub struct Gated;\n",
        )
        .unwrap();
        let workspace = Workspace::load(&copy).unwrap();
        let candidates = workspace.candidates(&all_files(&workspace));
        assert_eq!(names(&candidates), ["Plain Clone"]);
        assert_eq!(candidates[0].line, 1);
    }

    #[test]
    fn a_type_behind_a_feature_is_a_candidate_once_all_features_were_compiled() {
        let copy = testutil::copy_of("basic", "workspace-features");
        std::fs::write(
            copy.join("src/lib.rs"),
            "#[cfg(feature = \"x\")] #[derive(Clone)] pub struct Gated;\n\
             #[cfg(windows)] #[derive(Clone)] pub struct Platform;\n",
        )
        .unwrap();
        let workspace = Workspace::load(&copy).unwrap();
        let mut seen = all_files(&workspace);
        assert!(workspace.candidates(&seen).is_empty());
        seen.all_features = true;
        assert_eq!(names(&workspace.candidates(&seen)), ["Gated Clone"]);
    }

    #[test]
    fn a_member_that_a_package_outside_uses_is_not_closed() {
        let copy = testutil::copy_of("workspace", "workspace-outside");
        let closed = |workspace: &Workspace| -> Vec<bool> {
            workspace.files.iter().map(|file| file.closed).collect()
        };
        // app, core, shared.
        let before = Workspace::load(&copy).unwrap();
        assert_eq!(closed(&before), [true, false, true]);
        assert!(before.used_outside.is_empty());

        // As `cargo fuzz` makes it: a workspace of its own inside this one.
        let fuzz = copy.join("fuzz");
        std::fs::create_dir_all(fuzz.join("src")).unwrap();
        std::fs::write(fuzz.join("src/main.rs"), "fn main() {}\n").unwrap();
        let manifest = |dependency: &str| {
            format!(
                "[package]\nname = \"fuzz\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\
                 [workspace]\n[dependencies]\n{dependency}\n"
            )
        };
        let shared = std::fs::read_to_string(copy.join("shared/Cargo.toml")).unwrap();
        let name = shared.split('"').nth(1).unwrap();
        let uses = manifest(&format!("{name} = {{ path = \"../shared\" }}"));
        std::fs::write(fuzz.join("Cargo.toml"), uses).unwrap();
        let after = Workspace::load(&copy).unwrap();
        assert_eq!(closed(&after), [true, false, false]);
        assert_eq!(after.used_outside.len(), 1);
        assert_eq!(after.used_outside[0].member, name);
        assert!(after.used_outside[0].by.ends_with("fuzz/Cargo.toml"));

        // One that uses nothing of this workspace changes nothing.
        std::fs::write(fuzz.join("Cargo.toml"), manifest("")).unwrap();
        assert_eq!(
            closed(&Workspace::load(&copy).unwrap()),
            [true, false, true]
        );
    }

    #[test]
    fn a_package_without_a_library_is_closed() {
        // `visibility` can be published, so its public types are not candidates.
        let copy = testutil::copy_of("visibility", "workspace-binary");
        let library = Workspace::load(&copy).unwrap();
        assert!(!library.files[0].closed);
        assert!(!library.has_features);

        let source = std::fs::read_to_string(copy.join("src/lib.rs")).unwrap();
        std::fs::remove_file(copy.join("src/lib.rs")).unwrap();
        std::fs::write(
            copy.join("src/main.rs"),
            format!("{source}\nfn main() {{}}\n"),
        )
        .unwrap();
        let binary = Workspace::load(&copy).unwrap();
        assert!(binary.files[0].closed);
        let before = library.candidates(&all_files(&library)).len();
        let after = binary.candidates(&all_files(&binary)).len();
        assert!(after > before, "{after} candidates, {before} before");
    }

    #[test]
    fn an_edit_that_a_configuration_does_not_compile_is_not_a_stale_cache() {
        // `src/gated.rs` is only part of the crate with the feature on. After an edit to
        // it alone, the compile with the default features has nothing to rebuild.
        let copy = testutil::copy_of("features", "workspace-gated");
        let workspace = Workspace::load(&copy).unwrap();
        let request = crate::configure::Request::default();
        let baseline =
            crate::configure::baseline(&workspace, &Check::new(&copy), &request).unwrap();
        let gated: BTreeSet<DeriveId> = workspace
            .candidates(&baseline.seen)
            .iter()
            .filter(|c| c.file.ends_with("gated.rs") && c.tr == Trait::Hash)
            .map(|c| c.id)
            .collect();
        assert_eq!(gated.len(), 1);
        let mut files = testutil::files(&copy);
        let mut tree = Tree::new(&workspace, baseline.checks.clone(), &mut files);
        assert!(tree.build(&gated).unwrap().success);
    }

    #[test]
    fn a_workspace_knows_that_it_has_features() {
        assert!(
            Workspace::load(&testutil::fixture("features"))
                .unwrap()
                .has_features
        );
    }

    #[test]
    fn a_file_that_does_not_parse_is_skipped() {
        let copy = testutil::copy_of("basic", "workspace-skipped");
        std::fs::write(copy.join("src/broken.rs"), "struct {").unwrap();
        let workspace = Workspace::load(&copy).unwrap();
        assert_eq!(workspace.skipped.len(), 1);
        assert!(workspace.skipped[0].0.ends_with("src/broken.rs"));
        assert_eq!(workspace.files.len(), 1);
    }

    #[test]
    fn a_directory_outside_a_workspace_is_an_error() {
        let empty = testutil::TempDir::new("no-workspace");
        assert!(matches!(
            Workspace::load(empty.path()),
            Err(WorkspaceError::Metadata(_))
        ));
    }

    #[test]
    fn the_tree_writes_edits_and_puts_the_files_back() {
        let copy = testutil::copy_of("basic", "workspace-tree");
        let workspace = Workspace::load(&copy).unwrap();
        let file = &workspace.files[0];
        let all: BTreeSet<DeriveId> = workspace
            .candidates(&all_files(&workspace))
            .iter()
            .map(|c| c.id)
            .collect();
        let checks = vec![Check::new(&copy)];
        {
            let mut files = testutil::files(&copy);
            let mut tree = Tree::new(&workspace, checks.clone(), &mut files);
            tree.write(&all).unwrap();
            let edited = std::fs::read_to_string(&file.path).unwrap();
            assert_ne!(edited, file.source);
            assert!(!edited.contains("#[derive("));
        }
        assert_eq!(std::fs::read_to_string(&file.path).unwrap(), file.source);

        let mut files = testutil::files(&copy);
        let mut tree = Tree::new(&workspace, checks, &mut files);
        tree.write(&all).unwrap();
        files.finish().unwrap();
        drop(files);
        assert!(
            !std::fs::read_to_string(&file.path)
                .unwrap()
                .contains("#[derive(")
        );
    }
}
