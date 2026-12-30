//! Code for one system stays in this crate, or in one of the places written here.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// What gives away code written for one system.
const MARKS: [&str; 3] = ["std::os::unix", "libc::", "target_os"];

/// Folders whose files may hold any of them.
const FOLDERS: [(&str, &str); 2] = [
    ("crates/kyra-os/", "the crate made for it"),
    (
        "apps/desktop/src-tauri/src/update/",
        "the in-app update, which was not moved",
    ),
];

/// Files that may hold one of them, and hold it: the file, the mark, and why.
const FILES: [(&str, &str, &str); 9] = [
    (
        "apps/desktop/src-tauri/src/commands/review.rs",
        "target_os",
        "the program that opens a link",
    ),
    (
        "apps/desktop/src-tauri/src/daemon/client.rs",
        "libc::",
        "`serving_pid` gives the system's own type",
    ),
    (
        "apps/desktop/src-tauri/src/daemon/mod.rs",
        "target_os",
        "where Kyra's folder is",
    ),
    (
        "apps/desktop/src-tauri/src/menu.rs",
        "target_os",
        "each system has its own menu",
    ),
    (
        "apps/desktop/src-tauri/src/network.rs",
        "target_os",
        "the network is asked of macOS alone",
    ),
    (
        "apps/desktop/src-tauri/src/review/git.rs",
        "target_os",
        "where `git` is",
    ),
    (
        "apps/desktop/src-tauri/src/review/watch.rs",
        "target_os",
        "the names macOS writes",
    ),
    (
        "crates/kyra-sessiond/src/paths.rs",
        "target_os",
        "where Kyra's folder is",
    ),
    (
        "crates/kyra-sessiond/src/pty/unix.rs",
        "libc::",
        "what a Unix terminal says",
    ),
];

#[test]
fn code_for_one_system_is_only_where_it_is_expected() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut sources = vec!["apps/desktop/src-tauri/src".to_string()];
    for entry in fs::read_dir(root.join("crates")).expect("crates") {
        let name = entry.expect("entry").file_name();
        sources.push(format!("crates/{}/src", name.to_string_lossy()));
    }
    let mut files = Vec::new();
    for folder in &sources {
        rust_files(&root, folder, &mut files);
    }
    assert!(!files.is_empty(), "no file read under {}", root.display());

    let mut found = BTreeSet::new();
    for file in &files {
        let text = fs::read_to_string(root.join(file)).expect("source");
        // The tests at the end of a file may ask what they like of their system.
        for line in text.lines().take_while(|l| !l.starts_with("#[cfg(test)]")) {
            for mark in MARKS.iter().filter(|&&mark| line.contains(mark)) {
                found.insert((file.as_str(), *mark));
            }
        }
    }

    let unexpected: Vec<_> = found
        .iter()
        .filter(|&&(file, mark)| {
            !FOLDERS.iter().any(|&(folder, _)| file.starts_with(folder))
                && !FILES.iter().any(|&(f, m, _)| (f, m) == (file, mark))
        })
        .collect();
    assert!(
        unexpected.is_empty(),
        "code for one system outside its place: {unexpected:?}\n\
         Move it to `kyra-os`, or write the file in this test's list with its reason."
    );

    let folders = FOLDERS
        .iter()
        .filter(|&&(folder, _)| !found.iter().any(|&(file, _)| file.starts_with(folder)))
        .copied();
    let listed = FILES
        .iter()
        .filter(|&&(file, mark, _)| !found.contains(&(file, mark)))
        .map(|&(file, _, why)| (file, why));
    let unneeded: Vec<_> = folders.chain(listed).collect();
    assert!(
        unneeded.is_empty(),
        "nothing for one system there any more, so take it out of the list: {unneeded:?}"
    );
}

/// Every `.rs` under `folder`, as a path from `root` written with `/`.
fn rust_files(root: &Path, folder: &str, found: &mut Vec<String>) {
    for entry in fs::read_dir(root.join(folder)).expect("source folder") {
        let entry = entry.expect("entry");
        let path = format!("{folder}/{}", entry.file_name().to_string_lossy());
        if entry.file_type().expect("type").is_dir() {
            rust_files(root, &path, found);
        } else if path.ends_with(".rs") {
            found.push(path);
        }
    }
}
