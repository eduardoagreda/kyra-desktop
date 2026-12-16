//! How much of what a branch changed is in the main branch already. A pull request usually arrives as one new commit,
//! so the branch's own commits never do: the content is compared. Only with what is on this computer.

use super::changes::{changes, lossy, main_ref, text, Changes};
use super::docs::only_code;
use super::git::Git;
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The most bytes of names git is given; past it, it answers for every file.
const NAMES_LIMIT: usize = 400 * 1024;
const RAW: [&str; 4] = ["--raw", "--no-abbrev", "-z", "--no-renames"];

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InMain {
    /// Those of the `total` whose content arrived, though the main branch changed it later.
    pub files: usize,
    /// The files the branch changed, without the documents, as the whole branch lists them.
    pub total: usize,
    /// When the main branch was last brought from its remote, ms since the epoch; `None` for a local one, or when git
    /// does not say.
    pub as_of_ms: Option<u64>,
}

/// A file in a commit: its mode and its id, all zeros when it is not there.
type Side = (Vec<u8>, Vec<u8>);

/// The path, and what it was and became, of each record of a raw diff or log.
fn sides(out: &[u8]) -> Vec<(Vec<u8>, Side, Side)> {
    let mut tokens = out.split(|byte| *byte == 0);
    let mut found = Vec::new();
    while let Some(token) = tokens.next() {
        let Some(at) = token.iter().position(|byte| *byte == b':') else {
            continue;
        };
        let fields: Vec<&[u8]> = token[at + 1..].split(|byte| *byte == b' ').collect();
        let side = |mode: usize| {
            let field = |at: usize| fields.get(at).copied().unwrap_or_default().to_vec();
            (field(mode), field(mode + 2))
        };
        if let Some(path) = tokens.next() {
            found.push((path.to_vec(), side(0), side(1)));
        }
    }
    found
}

/// `None` when there is nothing to say: on the main branch itself, without one, or without changes.
pub fn in_main(git: &Git, root: &Path) -> Result<Option<InMain>> {
    let Changes {
        base, head, files, ..
    } = only_code(git, root, changes(git, root)?)?;
    let (Some(_), Some(head), Some(main)) = (&base.label, &head, main_ref(git, root)?) else {
        return Ok(None);
    };
    if files.is_empty() {
        return Ok(None);
    }
    let diff = |from: &str, to: &str| -> Result<_> {
        let args = [&["diff"], &RAW[..], &[from, to, "--"]].concat();
        Ok(sides(&git.run(root, &args)?))
    };
    let work = diff(&base.commit, head)?;
    let mine: HashSet<&[u8]> = work.iter().map(|(path, ..)| path.as_slice()).collect();
    let now: HashMap<Vec<u8>, Side> = diff(head, &main)?
        .into_iter()
        .filter(|(path, ..)| mine.contains(path.as_slice()))
        .map(|(path, _, there)| (path, there))
        .collect();
    let passed = passed(git, root, &base.commit, &main, &now)?;
    let arrived: HashSet<String> = work
        .iter()
        .filter(|(path, before, after)| match now.get(path) {
            None => true,
            // As it was before the branch: it never came, or it was taken back.
            Some(there) => there != before && passed.contains(&(path.clone(), after.clone())),
        })
        .map(|(path, ..)| lossy(path))
        .collect();
    let count = files
        .iter()
        .filter(|file| !file.uncommitted && arrived.contains(&file.path))
        .filter(|file| {
            let old = file.old_path.as_ref();
            old.is_none_or(|old| arrived.contains(old))
        })
        .count();
    Ok(Some(InMain {
        files: count,
        total: files.len(),
        as_of_ms: as_of(git, root, &main),
    }))
}

/// Everything the files of `now` have been in the main branch since `base`. Each merge counts as what it brought.
fn passed(
    git: &Git,
    root: &Path,
    base: &str,
    main: &str,
    now: &HashMap<Vec<u8>, Side>,
) -> Result<HashSet<(Vec<u8>, Side)>> {
    if now.is_empty() {
        return Ok(HashSet::new());
    }
    let mut paths: Vec<&[u8]> = now.keys().map(Vec::as_slice).collect();
    if paths.iter().map(|path| path.len() + 1).sum::<usize>() > NAMES_LIMIT {
        paths.clear();
    }
    let range = format!("{base}..{main}");
    let log = ["log", "--first-parent", "-m", "--format="];
    let args = [&log, &RAW[..], &[&range, "--"]].concat();
    let out = git.run_on(root, &args, &paths)?;
    Ok(sides(&out)
        .into_iter()
        .map(|(path, _, after)| (path, after))
        .collect())
}

/// The last time `main` moved or a fetch found it where it was. Nothing depends on it: what fails only says less.
fn as_of(git: &Git, root: &Path, main: &str) -> Option<u64> {
    let name = main.strip_prefix("refs/remotes/")?.split_once('/')?.1;
    let log = ["log", "-g", "-1", "--date=unix", "--format=%gd", main, "--"];
    let moved = git.run(root, &log).ok().and_then(text).and_then(|entry| {
        let (_, at) = entry.trim_end_matches('}').rsplit_once("@{")?;
        Some(at.parse::<u64>().ok()? * 1000)
    });
    moved.max(fetched(git, root, name))
}

/// The last fetch that brought `branch`, from any of the checkouts: each one notes its own.
fn fetched(git: &Git, root: &Path, branch: &str) -> Option<u64> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let out = git.run(root, &args).ok()?;
    let common = PathBuf::from(OsStr::from_bytes(out.trim_ascii_end()));
    let linked = fs::read_dir(common.join("worktrees")).into_iter().flatten();
    let dirs = linked.flatten().map(|entry| entry.path()).chain([common]);
    let named = format!("\tbranch '{branch}' of ");
    dirs.filter_map(|dir| {
        let file = dir.join("FETCH_HEAD");
        let notes = fs::read(&file).ok()?;
        let has = notes
            .windows(named.len())
            .any(|part| part == named.as_bytes());
        let at = has.then(|| fs::metadata(&file).ok()?.modified().ok())??;
        Some(at.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
    })
    .max()
}
