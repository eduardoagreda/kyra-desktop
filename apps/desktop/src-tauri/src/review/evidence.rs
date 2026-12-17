//! What the end-to-end tests of a SOL left on disk: captures and videos, by run. It lives outside the reviewed repo as
//! often as inside it, so it is looked for by SOL number, also beside the repo. Only read, and never through a link.

use super::docs::sol_numbers;
use super::elsewhere::{ms, Names, PRIVATE_FOLDERS};
use super::file::{read_disk_up_to, Disk};
use super::image::data_url;
use anyhow::{bail, Context, Result};
use base64::prelude::{Engine, BASE64_STANDARD};
use kyra_gitdir::Repo;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

const EVIDENCE: [&str; 3] = ["evidence", "evidencia", "evidencias"];
/// What Playwright writes by itself: its report, and the folder each test leaves its files in.
const REPORTS: [&str; 2] = ["report", "playwright-report"];
const RESULTS: [&str; 2] = ["results", "test-results"];
/// Folders that say what is in them, not which run it is from.
const KINDS: [&str; 4] = ["png", "captures", "images", "screenshots"];
const IMAGES: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
const VIDEOS: [&str; 3] = ["mp4", "webm", "mov"];
/// Big folders that never hold evidence.
const SKIPPED: [&str; 7] = [
    "node_modules",
    "target",
    "dist",
    "build",
    "vendor",
    "venv",
    "__pycache__",
];

/// How deep a folder named after a SOL is looked for, and how deep its evidence is inside it.
const SOL_DEPTH: usize = 3;
const EVIDENCE_DEPTH: usize = 4;
const RUN_DEPTH: usize = 8;
/// The most files of one evidence folder.
const FILES: usize = 5_000;
/// A report is a page of half a megabyte with the list inside; the captures are apart.
const REPORT_LIMIT: u64 = 16 * 1024 * 1024;
const REPORT_PART_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    /// Absolute: what to ask for it with.
    pub path: PathBuf,
    /// The test it is from, for a video.
    pub test: Option<String>,
}

/// The captures of one test; without a title when nothing says which test they are from.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Test {
    pub title: Option<String>,
    pub captures: Vec<Item>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    /// Its folder inside the evidence folder; the name of what holds that one when the files are loose in it.
    pub name: String,
    /// The folder beside the repo, or the repo, it was found in.
    pub place: String,
    /// When the last of it was written, ms since the epoch.
    pub latest_ms: u64,
    pub tests: Vec<Test>,
    pub videos: Vec<Item>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Evidence {
    /// The SOL numbers it was looked for by.
    pub sols: Vec<String>,
    /// The latest first.
    pub runs: Vec<Run>,
}

/// The evidence folders of the SOL numbers of `repo`'s reviewed checkout, and what is in them.
/// `home`: the user's home folder.
pub fn evidence(repo: &Repo, home: Option<&Path>) -> (Vec<PathBuf>, Evidence) {
    let mut names = Names::default();
    names.add(&repo.current);
    let folders = folders(repo, &names.sols, home);
    let beside = repo.main_root.parent().unwrap_or(&repo.main_root);
    let mut seen = HashSet::new();
    let mut runs: Vec<Run> = Vec::new();
    for folder in &folders {
        let place = folder.strip_prefix(beside).unwrap_or(folder);
        let place = place.iter().next().map(|part| part.to_string_lossy());
        for (run, sizes) in runs_of(folder, &place.unwrap_or_default()) {
            // The same run is often kept both in the worktree and outside the repo.
            if seen.insert((run.name.clone(), sizes)) {
                runs.push(run);
            }
        }
    }
    runs.sort_by(|a, b| {
        b.latest_ms
            .cmp(&a.latest_ms)
            .then_with(|| a.name.cmp(&b.name))
    });
    let sols = names.sols.into_iter().collect();
    (folders, Evidence { sols, runs })
}

fn folders(repo: &Repo, sols: &BTreeSet<String>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if sols.is_empty() {
        return found;
    }
    let mut roots = vec![repo.main_root.clone(), repo.current.root.clone()];
    if let Some(beside) = repo.main_root.parent() {
        let in_home = Some(beside) == home;
        let is_private = |name: &str| in_home && PRIVATE_FOLDERS.contains(&name);
        roots.extend(
            folders_in(beside)
                .into_iter()
                .filter(|(name, _)| !is_private(name))
                .map(|(_, path)| path),
        );
    }
    for root in roots {
        let name = root.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let of_sol = names_one(name, sols).unwrap_or(false);
        look_in(&root, of_sol, SOL_DEPTH, sols, &mut found);
    }
    // The main checkout and the reviewed one are often beside the repo too.
    let mut seen = HashSet::new();
    found.retain(|folder| seen.insert(folder.clone()));
    found
}

/// Whether `name` has one of `sols`; `None` when it has no number, and says nothing.
fn names_one(name: &str, sols: &BTreeSet<String>) -> Option<bool> {
    let own = sol_numbers(name);
    (!own.is_empty()).then(|| !own.is_disjoint(sols))
}

/// `of_sol`: the nearest folder above that names a SOL names one of ours.
fn look_in(
    dir: &Path,
    of_sol: bool,
    depth: usize,
    sols: &BTreeSet<String>,
    found: &mut Vec<PathBuf>,
) {
    if depth == 0 {
        return;
    }
    for (name, path) in folders_in(dir) {
        let named = names_one(&name, sols);
        let inside = named.unwrap_or(of_sol);
        if inside && EVIDENCE.contains(&name.to_lowercase().as_str()) {
            found.push(path);
        } else {
            let left = if named == Some(true) {
                EVIDENCE_DEPTH
            } else {
                depth - 1
            };
            look_in(&path, inside, left, sols, found);
        }
    }
}

/// The folders of `dir` worth looking into, by name. One that cannot be read has none.
fn folders_in(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut folders: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            // Of the entry itself: a link to a folder is no folder.
            let is_folder = entry.file_type().ok()?.is_dir();
            (is_folder && !name.starts_with('.') && !SKIPPED.contains(&name.as_str()))
                .then(|| (name, entry.path()))
        })
        .collect();
    folders.sort();
    folders
}

struct Media {
    path: PathBuf,
    is_video: bool,
    size: u64,
    ms: u64,
}

impl Media {
    fn file(&self) -> String {
        let name = self.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn stem(&self) -> String {
        let name = self.path.file_stem().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }
}

/// Where the files of a run are from, the best first: a run shows only the first kind it has.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    Own,
    Report,
    Results,
}

#[derive(Default)]
struct Found {
    files: BTreeMap<Origin, Vec<Media>>,
    report: Option<PathBuf>,
}

/// The run a folder is of, by its path inside the evidence folder, and what its files are.
fn run_of(dir: &Path) -> (PathBuf, Origin) {
    let parts: Vec<_> = dir.iter().collect();
    for (at, part) in parts.iter().enumerate() {
        let part = part.to_str().unwrap_or("");
        let origin = match part {
            _ if REPORTS.contains(&part) => Origin::Report,
            _ if RESULTS.contains(&part) => Origin::Results,
            _ => continue,
        };
        return (parts[..at].iter().collect(), origin);
    }
    let is_kind = |name: &std::ffi::OsStr| name.to_str().is_some_and(|name| KINDS.contains(&name));
    let run = match dir.file_name() {
        Some(name) if is_kind(name) => dir.parent().unwrap_or(dir),
        _ => dir,
    };
    (run.to_path_buf(), Origin::Own)
}

/// Each run of `folder`, with the names and sizes that tell a copy of it.
fn runs_of(folder: &Path, place: &str) -> Vec<(Run, Vec<(String, u64)>)> {
    let mut media = Vec::new();
    collect(folder, RUN_DEPTH, &mut media);
    let mut runs: BTreeMap<PathBuf, Found> = BTreeMap::new();
    for file in media {
        let Some(dir) = file
            .path
            .parent()
            .and_then(|dir| dir.strip_prefix(folder).ok())
        else {
            continue;
        };
        let (name, origin) = run_of(dir);
        let report = (origin == Origin::Report)
            .then(|| dir.iter().nth(name.iter().count()))
            .flatten()
            .map(|report| folder.join(&name).join(report));
        let found = runs.entry(name).or_default();
        found.report = found.report.take().or(report);
        found.files.entry(origin).or_default().push(file);
    }
    let loose = folder.parent().and_then(Path::file_name);
    let loose = loose.unwrap_or_default().to_string_lossy().into_owned();
    runs.into_iter()
        .map(|(name, found)| {
            let name = match name.to_string_lossy() {
                name if name.is_empty() => loose.clone(),
                name => name.into_owned(),
            };
            run(name, place.to_owned(), found)
        })
        .collect()
}

fn run(name: String, place: String, found: Found) -> (Run, Vec<(String, u64)>) {
    let listed = found.report.as_deref().map(report_list).unwrap_or_default();
    let best = |is_video: bool| {
        found.files.iter().find_map(|(origin, files)| {
            let files: Vec<&Media> = files.iter().filter(|f| f.is_video == is_video).collect();
            (!files.is_empty()).then_some((*origin, files))
        })
    };
    let (captures, videos) = (best(false), best(true));
    let shown = captures.iter().chain(&videos).flat_map(|(_, files)| files);
    let latest_ms = shown.clone().map(|file| file.ms).max().unwrap_or(0);
    let mut sizes: Vec<_> = shown.map(|file| (file.file(), file.size)).collect();
    sizes.sort();
    let mut tests: Vec<Test> = Vec::new();
    for (title, item) in captures
        .map(|(origin, files)| named(origin, &files, &listed))
        .unwrap_or_default()
    {
        match tests.iter_mut().find(|test| test.title == title) {
            Some(test) => test.captures.push(item),
            None => tests.push(Test {
                title,
                captures: vec![item],
            }),
        }
    }
    let videos = videos
        .map(|(origin, files)| named(origin, &files, &listed))
        .unwrap_or_default()
        .into_iter()
        .map(|(test, item)| Item { test, ..item })
        .collect();
    let run = Run {
        name,
        place,
        latest_ms,
        tests,
        videos,
    };
    (run, sizes)
}

/// `files` with the name and the test of each, in the order to show them.
fn named(origin: Origin, files: &[&Media], listed: &[Listed]) -> Vec<(Option<String>, Item)> {
    let item = |name: String, file: &Media| Item {
        name,
        path: file.path.clone(),
        test: None,
    };
    match origin {
        // A report names its files by what is in them; its list has the names the tests gave.
        Origin::Report => {
            let by_file: HashMap<String, &Media> = files.iter().map(|f| (f.file(), *f)).collect();
            let mut used = HashSet::new();
            let mut all = Vec::new();
            for entry in listed {
                if let Some(file) = by_file.get(&entry.file) {
                    used.insert(&entry.file);
                    all.push((Some(entry.test.clone()), item(entry.name.clone(), file)));
                }
            }
            let rest = files.iter().filter(|file| !used.contains(&file.file()));
            all.extend(rest.map(|file| (None, item(file.stem(), file))));
            all
        }
        Origin::Own => {
            let tests: HashMap<String, &str> = listed
                .iter()
                .map(|entry| (plain(&entry.name), entry.test.as_str()))
                .collect();
            let test = |file: &Media| tests.get(&plain(&file.stem())).map(|t| t.to_string());
            files
                .iter()
                .map(|file| (test(file), item(file.stem(), file)))
                .collect()
        }
        Origin::Results => files
            .iter()
            .map(|file| {
                let test = file.path.parent().and_then(Path::file_name);
                let test = test.map(|test| test.to_string_lossy().into_owned());
                (test, item(file.stem(), file))
            })
            .collect(),
    }
}

/// A name as compared: the file of a capture has `_` where its name had a blank.
fn plain(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect()
}

fn collect(dir: &Path, depth: usize, media: &mut Vec<Media>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if media.len() >= FILES {
            return;
        }
        // Of the entry itself, never of what a link points to.
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let path = entry.path();
        if meta.is_dir() {
            if depth > 1 {
                collect(&path, depth - 1, media);
            }
        } else if meta.is_file() && (has_extension(&path, &IMAGES) || has_extension(&path, &VIDEOS))
        {
            media.push(Media {
                is_video: has_extension(&path, &VIDEOS),
                size: meta.len(),
                ms: meta.modified().map_or(0, ms),
                path,
            });
        }
    }
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    let extension = path.extension().and_then(|e| e.to_str());
    extension.is_some_and(|e| extensions.contains(&e.to_ascii_lowercase().as_str()))
}

/// A file of a report: the name its test gave it, and that test.
struct Listed {
    test: String,
    name: String,
    file: String,
}

#[derive(Deserialize)]
struct Part {
    #[serde(default)]
    tests: Vec<PartTest>,
}

#[derive(Deserialize)]
struct PartTest {
    title: String,
    #[serde(default)]
    results: Vec<PartResult>,
}

#[derive(Deserialize)]
struct PartResult {
    #[serde(default)]
    attachments: Vec<Attachment>,
}

#[derive(Deserialize)]
struct Attachment {
    name: String,
    path: Option<String>,
}

/// What the Playwright report in `folder` says its files are. One that cannot be read says nothing: its files are still
/// shown, by the names they have.
fn report_list(folder: &Path) -> Vec<Listed> {
    read_report(folder).unwrap_or_else(|error| {
        eprintln!("kyra: {} has no usable list: {error:#}", folder.display());
        Vec::new()
    })
}

/// The page of a report carries a zip, as a data URL, with one JSON per test file.
fn read_report(folder: &Path) -> Result<Vec<Listed>> {
    const MARK: &[u8] = b"data:application/zip;base64,";
    let page = folder.join("index.html");
    let Disk::File { head, .. } = read_disk_up_to(folder, &page, REPORT_LIMIT)? else {
        bail!("there is no page");
    };
    let start = head
        .windows(MARK.len())
        .position(|window| window == MARK)
        .context("the page has no list")?
        + MARK.len();
    let is_code = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    let end = head[start..].iter().position(|b| !is_code(b));
    let end = end.map_or(head.len(), |len| start + len);
    let zip = BASE64_STANDARD.decode(&head[start..end])?;
    let mut zip = zip::ZipArchive::new(Cursor::new(zip))?;
    let mut listed = Vec::new();
    for index in 0..zip.len() {
        let mut json = Vec::new();
        zip.by_index(index)?
            .take(REPORT_PART_LIMIT)
            .read_to_end(&mut json)?;
        // The summary of the whole report is in there too, and has no tests of its own.
        let Ok(part) = serde_json::from_slice::<Part>(&json) else {
            continue;
        };
        for test in part.tests {
            for attachment in test.results.into_iter().flat_map(|r| r.attachments) {
                let file = attachment.path.as_deref().map(Path::new);
                let Some(file) = file.and_then(Path::file_name) else {
                    continue;
                };
                listed.push(Listed {
                    test: test.title.clone(),
                    name: attachment.name,
                    file: file.to_string_lossy().into_owned(),
                });
            }
        }
    }
    Ok(listed)
}

/// The folder of `folders` that holds `path`, which has to be spelled as it was listed.
fn holder<'a>(folders: &'a [PathBuf], path: &Path) -> Result<&'a Path> {
    let is_plain = |rel: &Path| {
        rel.components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    };
    let holds = |folder: &&PathBuf| path.strip_prefix(folder).is_ok_and(is_plain);
    let folder = folders.iter().find(holds);
    folder
        .map(PathBuf::as_path)
        .with_context(|| format!("{} is not in the evidence", path.display()))
}

/// The capture at `path`, of one of `folders`, as a data URL; `None` when it is gone, too big or no image.
pub fn capture(folders: &[PathBuf], path: &Path) -> Result<Option<String>> {
    data_url(holder(folders, path)?, path)
}

/// `path` when it is a video of one of `folders`, to hand to the player.
pub fn video(folders: &[PathBuf], path: &Path) -> Result<PathBuf> {
    let folder = holder(folders, path)?;
    let is_file = matches!(read_disk_up_to(folder, path, 0)?, Disk::File { .. });
    if !is_file || !has_extension(path, &VIDEOS) {
        bail!("{} is not a video", path.display());
    }
    Ok(path.to_path_buf())
}
