//! The source files on disk while a run edits them (ADR-0004, ADR-0013).
//!
//! Every write to a source file goes through [`Files`]. It knows what it last wrote, so it
//! never writes over a change that somebody else made in the meantime. Before it writes, it
//! saves the original content in a journal in the target directory, so that the next run
//! can put the files back when this one is killed.

use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// How long a lock is waited for before another run is taken to have it.
const LOCK_PATIENCE: Duration = Duration::from_millis(500);

/// The files that a run has edited or is about to edit.
///
/// Dropping it puts the original content back, unless [`Files::finish`] was called.
pub struct Files {
    /// The directory of the journal, which only this workspace uses.
    dir: PathBuf,
    /// Locked from the first write on. The system unlocks it when the process ends, however
    /// it ends, so a journal without a lock is from a run that was killed.
    lock: Option<File>,
    /// The journal is this run's own, or one that it has taken over from a killed run. It
    /// does not remove any other.
    owns_journal: bool,
    held: BTreeMap<PathBuf, Held>,
}

struct Held {
    original: String,
    /// What is on disk, as far as this process knows.
    current: String,
}

/// What the journal has for one file.
#[derive(Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    original: String,
    /// What was on disk before the write that the journal was saved for, and what that
    /// write puts there. A run can be killed on either side of it.
    before: String,
    after: String,
}

#[derive(Debug)]
pub enum FilesError {
    Io(PathBuf, io::Error),
    /// The file does not have the content that was last written to it.
    Changed(PathBuf),
    /// The journal could not be written or read. Nothing was edited because of it.
    Journal(PathBuf, String),
    /// Another run has the lock.
    Busy,
    /// A run was killed after this one started.
    Leftover,
}

impl std::fmt::Display for FilesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FilesError::Io(path, e) => write!(f, "{}: {e}", path.display()),
            FilesError::Changed(path) => write!(
                f,
                "{} was changed by something else during the run",
                path.display()
            ),
            FilesError::Journal(path, why) => write!(
                f,
                "the backup of the source files, {}, cannot be used: {why}",
                path.display()
            ),
            FilesError::Busy => write!(f, "another cargo underive is running on this workspace"),
            FilesError::Leftover => write!(
                f,
                "another cargo underive was killed and has left source files edited; run \
                 `cargo underive` again to put them back"
            ),
        }
    }
}

impl std::error::Error for FilesError {}

/// What came of putting files back.
#[derive(Default)]
pub struct Restored {
    pub put_back: Vec<PathBuf>,
    /// The files that somebody else had changed. They are left as they are, and their
    /// original content is in the second path.
    pub left: Vec<(PathBuf, PathBuf)>,
    pub failed: Vec<(PathBuf, String)>,
}

impl Restored {
    /// What to tell the user when not every file was put back.
    pub fn problem(&self) -> Option<String> {
        let mut parts = Vec::new();
        for (path, saved) in &self.left {
            parts.push(format!(
                "{} was changed by something else, so it is left as it is, and derives can be \
                 missing from it; its content from before the run is in {}",
                path.display(),
                saved.display()
            ));
        }
        for (path, why) in &self.failed {
            parts.push(format!(
                "{} could not be put back: {why}; the next `cargo underive` tries again",
                path.display()
            ));
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

/// The directory of the journal of the workspace at `root`. Workspaces can share a target
/// directory, so the name has a hash of the root (FNV-1a, which stays the same between
/// versions of the standard library).
pub fn journal_dir(target_directory: &Path, root: &Path) -> PathBuf {
    let hash = root
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    target_directory
        .join("cargo-underive")
        .join(format!("{hash:016x}"))
}

impl Files {
    /// Starts with no files, after putting back what a killed run has left edited.
    ///
    /// Without a journal nothing is created here: the target directory may not exist yet,
    /// and cargo marks it as a cache only when it makes it itself.
    pub fn open(dir: &Path) -> Result<(Files, Restored), FilesError> {
        let mut files = Files {
            dir: dir.to_path_buf(),
            lock: None,
            owns_journal: false,
            held: BTreeMap::new(),
        };
        if !files.journal().exists() {
            return Ok((files, Restored::default()));
        }
        files.lock()?;
        // The run it belongs to can have ended before the lock was taken.
        let text = match std::fs::read(files.journal()) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok((files, Restored::default()));
            }
            Err(e) => return Err(files.unusable(e)),
        };
        let entries: Vec<Entry> = serde_json::from_slice(&text).map_err(|e| files.unusable(e))?;
        for entry in entries {
            // Writing a file empties it first, and the run can have been killed there.
            let current = match std::fs::read(&entry.path) {
                Ok(disk) if disk.is_empty() => String::new(),
                Ok(disk) if disk == entry.before.as_bytes() => entry.before,
                Ok(disk) if disk == entry.after.as_bytes() => entry.after,
                // Somebody else changed it. The content that is not the original says that
                // the run had edited it, so that it is not passed over.
                _ if entry.after == entry.original => entry.before,
                _ => entry.after,
            };
            let held = Held {
                original: entry.original,
                current,
            };
            files.held.insert(entry.path, held);
        }
        files.owns_journal = true;
        let restored = files.restore();
        Ok((files, restored))
    }

    /// Adds a file with the content that it is known to have. A file that is there already
    /// stays as it is.
    pub fn hold(&mut self, path: &Path, content: &str) {
        if !self.held.contains_key(path) {
            let held = Held {
                original: content.to_owned(),
                current: content.to_owned(),
            };
            self.held.insert(path.to_path_buf(), held);
        }
    }

    /// What was last written to a file, or its original content when nothing was. `None`
    /// for a file that was not added.
    pub fn current(&self, path: &Path) -> Option<&str> {
        self.held.get(path).map(|held| held.current.as_str())
    }

    /// Writes new content to files that were added with [`Files::hold`]. Nothing is written
    /// when one of the files, these or others, was changed by somebody else.
    pub fn write(&mut self, changes: &BTreeMap<PathBuf, String>) -> Result<(), FilesError> {
        if self.lock.is_none() {
            self.lock()?;
            if self.journal().exists() {
                self.lock = None;
                return Err(FilesError::Leftover);
            }
        }
        self.check()?;
        self.save(changes)?;
        self.owns_journal = true;
        for (path, text) in changes {
            self.put(path, text, false)?;
        }
        Ok(())
    }

    /// Writes the current content of files again, which gives them a new modification time.
    pub fn touch(&mut self, paths: &[&PathBuf]) -> Result<(), FilesError> {
        self.check()?;
        for path in paths {
            if let Some(text) = self.current(path).map(str::to_owned) {
                self.put(path, &text, false)?;
            }
        }
        Ok(())
    }

    /// An error when a file does not have the content that was last written to it.
    pub fn check(&self) -> Result<(), FilesError> {
        let changed = |(path, held): &(&PathBuf, &Held)| {
            !std::fs::read(path).is_ok_and(|disk| disk == held.current.as_bytes())
        };
        match self.held.iter().find(changed) {
            Some((path, _)) => Err(FilesError::Changed(path.clone())),
            None => Ok(()),
        }
    }

    /// Puts the original content of every file back. The files that somebody else changed
    /// are left as they are. The journal goes too, unless a file could not be written.
    pub fn restore(&mut self) -> Restored {
        let originals = self.held.iter();
        let originals = originals
            .map(|(path, held)| (path.clone(), held.original.clone()))
            .collect();
        let mut restored = self.put_back(&originals);
        if restored.failed.is_empty()
            && let Err(e) = self.finish()
        {
            restored.failed.push((self.journal(), e.to_string()));
        }
        restored
    }

    /// Goes back to earlier content, one file at a time: a file that cannot be written, or
    /// that somebody else changed, does not keep the others from being put back.
    pub fn put_back(&mut self, to: &BTreeMap<PathBuf, String>) -> Restored {
        // For content that is not the original, in case of a kill right here. The way back
        // is not given up when the journal cannot be written.
        if to
            .iter()
            .any(|(path, text)| self.held.get(path).is_some_and(|h| h.original != *text))
        {
            let _ = self.save(to);
        }
        let mut restored = Restored::default();
        for (path, text) in to {
            let Some(held) = self.held.get(path).filter(|held| held.current != *text) else {
                continue;
            };
            let disk = std::fs::read(path).ok();
            if disk.as_deref() == Some(text.as_bytes()) {
                continue;
            }
            if disk.as_deref() == Some(held.current.as_bytes()) {
                match self.put(path, text, true) {
                    Ok(()) => restored.put_back.push(path.clone()),
                    Err(FilesError::Io(_, e)) => {
                        restored.failed.push((path.clone(), e.to_string()))
                    }
                    Err(e) => restored.failed.push((path.clone(), e.to_string())),
                }
                continue;
            }
            match self.save_copy(path, &held.original) {
                Ok(saved) => {
                    self.held.remove(path);
                    restored.left.push((path.clone(), saved));
                }
                Err(e) => restored.failed.push((path.clone(), e.to_string())),
            }
        }
        restored
    }

    /// Leaves the files as they are now, and removes the journal.
    pub fn finish(&mut self) -> Result<(), FilesError> {
        self.held.clear();
        if !std::mem::take(&mut self.owns_journal) {
            return Ok(());
        }
        match std::fs::remove_file(self.journal()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(self.unusable(e)),
            _ => Ok(()),
        }
    }

    fn journal(&self) -> PathBuf {
        self.dir.join("journal.json")
    }

    fn unusable(&self, why: impl std::fmt::Display) -> FilesError {
        FilesError::Journal(self.journal(), why.to_string())
    }

    fn lock(&mut self) -> Result<(), FilesError> {
        std::fs::create_dir_all(&self.dir).map_err(|e| self.unusable(e))?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("lock"))
            .map_err(|e| self.unusable(e))?;
        // A process that is being started has a copy of every open file of the one that
        // starts it, for a moment, and with it the lock. So the lock of a run that has just
        // ended can still seem to be taken.
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if started.elapsed() < LOCK_PATIENCE => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(TryLockError::WouldBlock) => return Err(FilesError::Busy),
                // Some network file systems have no locks. cargo goes on without one too.
                Err(TryLockError::Error(e)) if e.kind() == io::ErrorKind::Unsupported => break,
                Err(TryLockError::Error(e)) => return Err(self.unusable(e)),
            }
        }
        self.lock = Some(file);
        Ok(())
    }

    /// Saves the journal for a write of `changes`. It is on the disk when this returns, and
    /// the one before it stays whole until then.
    fn save(&self, changes: &BTreeMap<PathBuf, String>) -> Result<(), FilesError> {
        let entries: Vec<Entry> = self
            .held
            .iter()
            .map(|(path, held)| Entry {
                path: path.clone(),
                original: held.original.clone(),
                before: held.current.clone(),
                after: changes.get(path).unwrap_or(&held.current).clone(),
            })
            .collect();
        let text = serde_json::to_vec(&entries).map_err(|e| self.unusable(e))?;
        let new = self.dir.join("journal.new");
        let written = File::create(&new)
            .and_then(|mut file| {
                file.write_all(&text)?;
                file.sync_all()
            })
            .and_then(|()| std::fs::rename(&new, self.journal()));
        written.map_err(|e| self.unusable(e))?;
        // The new name is on the disk as well after this. Windows cannot open a directory
        // this way, and does not need it.
        if let Ok(dir) = File::open(&self.dir) {
            let _ = dir.sync_all();
        }
        Ok(())
    }

    /// Writes one file, and keeps track of what is on disk also when that fails halfway.
    fn put(&mut self, path: &Path, text: &str, sync: bool) -> Result<(), FilesError> {
        let written = File::create(path).and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            if sync { file.sync_all() } else { Ok(()) }
        });
        if let Some(held) = self.held.get_mut(path) {
            match &written {
                Ok(()) => held.current = text.to_owned(),
                Err(_) => {
                    if let Ok(disk) = std::fs::read_to_string(path)
                        && text.starts_with(&disk)
                    {
                        held.current = disk;
                    }
                }
            }
        }
        written.map_err(|e| FilesError::Io(path.to_path_buf(), e))
    }

    /// Saves `text` next to the journal, for a file that is left as somebody else wrote it.
    fn save_copy(&self, path: &Path, text: &str) -> io::Result<PathBuf> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // A copy from an earlier run is not written over.
        let mut number = 1;
        loop {
            let copy = self.dir.join(format!("saved-{number}-{name}"));
            match File::create_new(&copy) {
                Ok(mut file) => {
                    file.write_all(text.as_bytes())?;
                    file.sync_all()?;
                    return Ok(copy);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => number += 1,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        if !self.held.is_empty() {
            self.restore();
        }
        // Closing the file is not enough while a child process still has a copy of it.
        if let Some(lock) = &self.lock {
            let _ = lock.unlock();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn changes(path: &Path, text: &str) -> BTreeMap<PathBuf, String> {
        BTreeMap::from([(path.to_path_buf(), text.to_owned())])
    }

    /// A directory with a source file in it, and where the journal goes.
    fn setup(label: &str) -> (TempDir, PathBuf, PathBuf) {
        let temp = TempDir::new(label);
        let source = temp.path().join("lib.rs");
        std::fs::write(&source, "original").unwrap();
        let dir = journal_dir(&temp.path().join("target"), temp.path());
        (temp, source, dir)
    }

    fn open(dir: &Path) -> Files {
        let (files, restored) = Files::open(dir).unwrap();
        assert!(restored.put_back.is_empty() && restored.problem().is_none());
        files
    }

    /// Ends as a killed process does: the lock is gone, and nothing was put back.
    fn kill(mut files: Files) {
        files.held.clear();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn dropping_puts_the_files_back_and_finishing_leaves_them() {
        let (_temp, source, dir) = setup("files-drop");
        let mut files = open(&dir);
        assert!(!dir.exists(), "nothing is made before the first write");
        files.hold(&source, "original");
        files.write(&changes(&source, "edited")).unwrap();
        assert_eq!(read(&source), "edited");
        assert!(files.journal().exists());
        drop(files);
        assert_eq!(read(&source), "original");
        assert!(!dir.join("journal.json").exists());

        let mut files = open(&dir);
        files.hold(&source, "original");
        files.write(&changes(&source, "edited")).unwrap();
        files.finish().unwrap();
        drop(files);
        assert_eq!(read(&source), "edited");
        open(&dir);
        assert_eq!(read(&source), "edited");
    }

    #[test]
    fn the_next_run_puts_back_what_a_killed_one_left() {
        let (_temp, source, dir) = setup("files-killed");
        // Killed after a write, after emptying the file, and before the write.
        for on_disk in ["second", "", "first"] {
            std::fs::write(&source, "original").unwrap();
            let mut files = open(&dir);
            files.hold(&source, "original");
            files.write(&changes(&source, "first")).unwrap();
            files.write(&changes(&source, "second")).unwrap();
            kill(files);
            std::fs::write(&source, on_disk).unwrap();

            let (_files, restored) = Files::open(&dir).unwrap();
            assert_eq!(
                restored.put_back,
                std::slice::from_ref(&source),
                "{on_disk:?}"
            );
            assert!(restored.problem().is_none());
            assert_eq!(read(&source), "original");
            assert!(!dir.join("journal.json").exists());
        }
    }

    #[test]
    fn a_file_changed_after_a_kill_is_left_and_its_original_is_saved() {
        let (_temp, source, dir) = setup("files-killed-changed");
        for number in 1..=2 {
            std::fs::write(&source, "original").unwrap();
            let mut files = open(&dir);
            files.hold(&source, "original");
            files.write(&changes(&source, "edited")).unwrap();
            kill(files);
            std::fs::write(&source, "edited, and more work").unwrap();

            let (_files, restored) = Files::open(&dir).unwrap();
            assert_eq!(read(&source), "edited, and more work");
            let saved = dir.join(format!("saved-{number}-lib.rs"));
            assert_eq!(restored.left, [(source.clone(), saved.clone())]);
            assert_eq!(read(&saved), "original");
            assert!(restored.problem().unwrap().contains("saved-"));
        }
        // It is said once: the journal is gone.
        open(&dir);
    }

    #[test]
    fn a_change_by_somebody_else_is_never_written_over() {
        let (temp, source, dir) = setup("files-changed");
        let other = temp.path().join("other.rs");
        std::fs::write(&other, "other").unwrap();
        let mut files = open(&dir);
        files.hold(&source, "original");
        files.hold(&other, "other");
        let mut both = changes(&source, "edited");
        both.extend(changes(&other, "other edited"));
        files.write(&both).unwrap();
        std::fs::write(&source, "my work").unwrap();

        let error = files.write(&changes(&other, "again")).unwrap_err();
        assert!(matches!(error, FilesError::Changed(path) if path == source));
        assert!(files.touch(&[&other]).is_err());
        assert_eq!(read(&other), "other edited");
        let restored = files.restore();
        assert_eq!(restored.put_back, std::slice::from_ref(&other));
        assert_eq!(restored.left.len(), 1);
        assert_eq!(read(&source), "my work");
        assert_eq!(read(&other), "other");
    }

    #[test]
    fn the_saved_copy_is_the_original_also_on_the_way_to_other_content() {
        let (_temp, source, dir) = setup("files-put-back");
        let mut files = open(&dir);
        files.hold(&source, "original");
        files.write(&changes(&source, "fixed")).unwrap();
        files.write(&changes(&source, "fixed, no imports")).unwrap();
        assert!(
            files
                .put_back(&changes(&source, "fixed"))
                .problem()
                .is_none()
        );
        assert_eq!(read(&source), "fixed");
        std::fs::write(&source, "my work").unwrap();
        let restored = files.put_back(&changes(&source, "fixed again"));
        assert_eq!(read(&restored.left[0].1), "original");
        files.write(&BTreeMap::new()).unwrap();
        files.finish().unwrap();
        assert_eq!(read(&source), "my work");
    }

    #[test]
    fn a_file_that_changed_since_it_was_read_is_not_edited() {
        let (_temp, source, dir) = setup("files-stale");
        let mut files = open(&dir);
        files.hold(&source, "what it was when it was read");
        assert!(matches!(
            files.write(&changes(&source, "edited")),
            Err(FilesError::Changed(_))
        ));
        drop(files);
        assert_eq!(read(&source), "original");
    }

    #[test]
    fn two_runs_do_not_edit_one_workspace() {
        let (_temp, source, dir) = setup("files-lock");
        let mut late = open(&dir);
        late.hold(&source, "original");
        let mut first = open(&dir);
        first.hold(&source, "original");
        first.write(&changes(&source, "edited")).unwrap();
        // One that starts now, and one that had started before the first one wrote.
        assert!(matches!(Files::open(&dir), Err(FilesError::Busy)));
        let write = changes(&source, "late");
        assert!(matches!(late.write(&write), Err(FilesError::Busy)));
        kill(first);
        assert!(matches!(late.write(&write), Err(FilesError::Leftover)));
        drop(late);
        assert_eq!(
            read(&source),
            "edited",
            "the journal of the first one decides"
        );
        let (_files, restored) = Files::open(&dir).unwrap();
        assert_eq!(restored.put_back.len(), 1);
        assert_eq!(read(&source), "original");
    }

    #[test]
    fn a_file_that_cannot_be_put_back_keeps_the_journal() {
        let (_temp, source, dir) = setup("files-failed");
        let mut files = open(&dir);
        files.hold(&source, "original");
        files.write(&changes(&source, "edited")).unwrap();
        let writable = std::fs::metadata(&source).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        std::fs::set_permissions(&source, read_only).unwrap();
        // A superuser can write it all the same.
        if File::options().write(true).open(&source).is_ok() {
            return;
        }
        let restored = files.restore();
        assert_eq!(restored.failed.len(), 1);
        assert!(restored.problem().unwrap().contains("tries again"));
        drop(files);
        assert!(dir.join("journal.json").exists());
        std::fs::set_permissions(&source, writable).unwrap();
        let (_files, restored) = Files::open(&dir).unwrap();
        assert_eq!(restored.put_back.len(), 1);
        assert_eq!(read(&source), "original");
    }

    #[test]
    fn a_journal_that_cannot_be_read_is_an_error_and_stays() {
        let (_temp, _source, dir) = setup("files-broken");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("journal.json"), "{").unwrap();
        assert!(matches!(Files::open(&dir), Err(FilesError::Journal(..))));
        assert!(dir.join("journal.json").exists());
    }
}
