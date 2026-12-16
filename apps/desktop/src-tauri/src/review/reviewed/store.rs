//! The record of every checkout, in memory and in a file of Kyra's own.

use crate::commands::private_file::write_atomic;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// The store's file inside Kyra's folder.
pub const FILE: &str = "reviewed.json";
/// Where a file that makes no sense is put, so that what it holds is not lost.
const DAMAGED: &str = "reviewed.damaged.json";
/// The format of `FILE`. A file of a newer one is never read as this one, nor overwritten.
const VERSION: u64 = 1;
/// The most checkouts remembered: the ones used last.
const KEPT: usize = 200;

/// What Kyra remembers of one checkout.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Record {
    /// The commit everything after is still to be read (the empty tree in a repo without commits).
    pub base: String,
    /// `HEAD` when the checkout was last listed.
    pub head: Option<String>,
    /// Heads this checkout left (another branch, a rewritten history) with commits still to be read, oldest first.
    #[serde(default)]
    pub left: Vec<String>,
    /// Files that were uncommitted when marked, with the content they had.
    #[serde(default)]
    pub marked: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    root: String,
    #[serde(flatten)]
    record: Record,
    used: u64,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u64,
    checkouts: Vec<Saved>,
}

#[derive(Deserialize)]
struct Peek {
    version: u64,
}

struct Slot {
    record: Record,
    used: u64,
}

#[derive(Default)]
struct State {
    records: HashMap<PathBuf, Slot>,
    tick: u64,
    /// Changes whenever a mark is applied, so that a listing that started before it can tell.
    generation: u64,
    /// Counts the changes that have to reach the file.
    sequence: u64,
    /// The file is of a newer version, or could not be read: it is used as empty and never written.
    frozen: bool,
}

/// The records of every checkout, in memory and (when it has a folder) in `FILE`. No lock is held while git runs or a
/// file is read, and a file that cannot be read or written never fails a review.
#[derive(Default)]
pub struct Reviewed {
    dir: Option<PathBuf>,
    state: Mutex<State>,
    /// The last `sequence` written, so a slow write never replaces a newer one.
    written: Mutex<u64>,
    /// The last write failed: the next listing writes again, also when nothing changed.
    unsaved: AtomicBool,
}

impl Reviewed {
    /// Remembers nothing beyond this process: what tests and states without a folder use.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Remembers in `dir/FILE`. A file that is missing, damaged (it is put aside), newer or unreadable (both are left as
    /// they are) is no records, with the error logged.
    pub fn at(dir: &Path) -> Self {
        let mut state = State::default();
        match fs::read(dir.join(FILE)) {
            Ok(bytes) => match parse(&bytes) {
                Ok(Some(slots)) => {
                    state.tick = slots.values().map(|slot| slot.used).max().unwrap_or(0);
                    state.records = slots;
                }
                Ok(None) => {
                    eprintln!("kyra: {FILE} is of a newer version; it is left as it is");
                    state.frozen = true;
                }
                Err(error) => {
                    eprintln!("kyra: {FILE} is damaged and goes to {DAMAGED}: {error}");
                    if let Err(error) = fs::rename(dir.join(FILE), dir.join(DAMAGED)) {
                        eprintln!("kyra: cannot put {FILE} aside: {error}");
                        state.frozen = true;
                    }
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!("kyra: cannot read {FILE}; it is left as it is: {error}");
                state.frozen = true;
            }
        }
        Self {
            dir: Some(dir.to_owned()),
            state: Mutex::new(state),
            written: Mutex::new(0),
            unsaved: AtomicBool::new(false),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The record of `root` and the generation it was read at.
    pub(super) fn snapshot(&self, root: &Path) -> (u64, Option<Record>) {
        let state = self.state();
        (
            state.generation,
            state.records.get(root).map(|slot| slot.record.clone()),
        )
    }

    pub fn generation(&self) -> u64 {
        self.state().generation
    }

    /// Keeps what a listing decided, unless a mark came in since `generation`: then the listing starts over. Nothing is
    /// written when nothing changed and the last write went well.
    pub(super) fn commit(&self, root: &Path, generation: u64, record: Record) -> bool {
        let mut state = self.state();
        if state.generation != generation {
            return false;
        }
        state.tick += 1;
        let used = state.tick;
        match state.records.get_mut(root) {
            Some(slot) if slot.record == record && !self.unsaved.load(Ordering::Relaxed) => {
                slot.used = used;
            }
            _ => {
                let write = self.insert(&mut state, root, record, used);
                drop(state);
                self.persist(write);
            }
        }
        true
    }

    /// Applies a mark: `make` gets the record there is.
    pub(super) fn mark(&self, root: &Path, make: impl FnOnce(Option<&Record>) -> Record) {
        let mut state = self.state();
        state.generation += 1;
        state.tick += 1;
        let used = state.tick;
        let record = make(state.records.get(root).map(|slot| &slot.record));
        let write = self.insert(&mut state, root, record, used);
        drop(state);
        self.persist(write);
    }

    /// The bytes to write, with their sequence, when there is a file to write.
    fn insert(
        &self,
        state: &mut State,
        root: &Path,
        record: Record,
        used: u64,
    ) -> Option<(u64, Vec<u8>)> {
        state.records.insert(root.to_owned(), Slot { record, used });
        while state.records.len() > KEPT {
            let oldest = state
                .records
                .iter()
                .min_by_key(|(_, slot)| slot.used)
                .map(|(root, _)| root.clone());
            match oldest {
                Some(root) => state.records.remove(&root),
                None => break,
            };
        }
        state.sequence += 1;
        if self.dir.is_none() || state.frozen {
            return None;
        }
        let mut checkouts: Vec<Saved> = state
            .records
            .iter()
            .filter_map(|(root, slot)| {
                Some(Saved {
                    root: root.to_str()?.to_owned(),
                    record: slot.record.clone(),
                    used: slot.used,
                })
            })
            .collect();
        checkouts.sort_by(|a, b| a.root.cmp(&b.root));
        let stored = Stored {
            version: VERSION,
            checkouts,
        };
        match serde_json::to_vec_pretty(&stored) {
            Ok(bytes) => Some((state.sequence, bytes)),
            Err(error) => {
                eprintln!("kyra: cannot save {FILE}: {error}");
                None
            }
        }
    }

    fn persist(&self, write: Option<(u64, Vec<u8>)>) {
        let (Some(dir), Some((sequence, bytes))) = (&self.dir, write) else {
            return;
        };
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if sequence <= *written {
            return;
        }
        *written = sequence;
        let result = write_atomic(dir, FILE, &bytes);
        self.unsaved.store(result.is_err(), Ordering::Relaxed);
        if let Err(error) = result {
            eprintln!("kyra: cannot save {FILE}: {error:#}");
        }
    }
}

/// `None` when the file is of a newer version.
fn parse(bytes: &[u8]) -> Result<Option<HashMap<PathBuf, Slot>>> {
    let peek: Peek = serde_json::from_slice(bytes)?;
    if peek.version > VERSION {
        return Ok(None);
    }
    let stored: Stored = serde_json::from_slice(bytes)?;
    Ok(Some(
        stored
            .checkouts
            .into_iter()
            .map(|saved| {
                let slot = Slot {
                    record: saved.record,
                    used: saved.used,
                };
                (PathBuf::from(saved.root), slot)
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(base: &str) -> Record {
        Record {
            base: base.to_owned(),
            head: Some("h".to_owned()),
            left: vec!["l".to_owned()],
            marked: BTreeMap::from([("a.ts".to_owned(), "file:1".to_owned())]),
        }
    }

    #[test]
    fn a_record_comes_back_whole_from_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = Path::new("/repo");
        assert!(Reviewed::at(dir.path()).commit(root, 0, record("b")));
        let (_, read) = Reviewed::at(dir.path()).snapshot(root);
        assert_eq!(read, Some(record("b")));
    }

    #[test]
    fn a_listing_older_than_a_mark_keeps_nothing() {
        let reviewed = Reviewed::in_memory();
        let root = Path::new("/repo");
        let (generation, _) = reviewed.snapshot(root);
        reviewed.mark(root, |_| record("marked"));
        assert!(!reviewed.commit(root, generation, record("listed")));
        assert_eq!(reviewed.snapshot(root).1, Some(record("marked")));
    }

    #[test]
    fn a_write_that_failed_is_made_at_the_next_listing_even_without_a_change() {
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("kyra");
        let root = Path::new("/repo");
        let reviewed = Reviewed::at(&dir);
        // A file where the folder should be: nothing can be written.
        fs::write(&dir, "in the way").unwrap();
        assert!(reviewed.commit(root, 0, record("b")));
        fs::remove_file(&dir).unwrap();
        assert!(reviewed.commit(root, 0, record("b")));
        assert_eq!(Reviewed::at(&dir).snapshot(root).1, Some(record("b")));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        // A folder in its place stands for any read error that is not "missing".
        fs::create_dir(dir.path().join(FILE)).unwrap();
        fs::write(dir.path().join(FILE).join("inside"), "kept").unwrap();
        let reviewed = Reviewed::at(dir.path());
        assert!(reviewed.state().frozen);
        assert!(reviewed.commit(Path::new("/repo"), 0, record("b")));
        assert_eq!(reviewed.snapshot(Path::new("/repo")).1, Some(record("b")));
        assert!(!dir.path().join(format!("{FILE}.tmp")).exists());
    }

    #[test]
    fn a_file_that_makes_no_sense_is_put_aside_before_a_new_one_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let root = Path::new("/repo");
        fs::write(dir.path().join(FILE), "{ not json").unwrap();
        let reviewed = Reviewed::at(dir.path());
        assert!(reviewed.commit(root, 0, record("b")));
        let aside = fs::read_to_string(dir.path().join(DAMAGED)).unwrap();
        assert_eq!(aside, "{ not json");
        assert_eq!(Reviewed::at(dir.path()).snapshot(root).1, Some(record("b")));
    }

    #[test]
    fn only_the_checkouts_used_last_are_kept() {
        let reviewed = Reviewed::in_memory();
        let root = |n: usize| PathBuf::from(format!("/repo{n}"));
        for n in 0..KEPT {
            assert!(reviewed.commit(&root(n), 0, record("b")));
        }
        // Listed again without a change: it counts as used.
        assert!(reviewed.commit(&root(0), 0, record("b")));
        assert!(reviewed.commit(&root(KEPT), 0, record("b")));
        assert!(reviewed.snapshot(&root(0)).1.is_some());
        assert!(reviewed.snapshot(&root(1)).1.is_none());
        assert!(reviewed.snapshot(&root(KEPT)).1.is_some());
    }
}
