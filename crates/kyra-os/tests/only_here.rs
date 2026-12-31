//! Code for one system stays in this crate, or in one of the places written here.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// What gives away code written for one system, wherever it is in a line.
const WORDS: [&str; 6] = [
    "libc::",
    "target_os",
    "target_family",
    "windows_sys",
    "webview2_com",
    "windows_core",
];
/// The mark of anything of `std::os`, also when `use std::{…}` leaves only `os::` in its line.
const STD_OS: &str = "std::os";
/// The mark of a condition on `unix` or `windows`, in `cfg(…)`, `cfg!(…)` or `cfg_attr(…)`, however deep.
const CONDITION: &str = "a condition on unix or windows";

/// Folders whose files may hold any of them.
const FOLDERS: [(&str, &str); 2] = [
    ("crates/kyra-os/", "the crate made for it"),
    (
        "apps/desktop/src-tauri/src/update/",
        "the in-app update, which was not moved",
    ),
];

/// Files that may hold one of them, and hold it: the file, the mark, and why.
const FILES: [(&str, &str, &str); 20] = [
    (
        "apps/desktop/src-tauri/src/menu/windows.rs",
        "webview2_com",
        "Copy and Paste in Tauri's webview, which `kyra-os` does not know",
    ),
    (
        "apps/desktop/src-tauri/src/menu/windows.rs",
        "windows_core",
        "Copy and Paste in Tauri's webview, which `kyra-os` does not know",
    ),
    (
        "apps/desktop/src-tauri/src/commands/folder.rs",
        CONDITION,
        "what names the home folder",
    ),
    (
        "apps/desktop/src-tauri/src/commands/review.rs",
        CONDITION,
        "no review on Windows yet, and how a link is opened there",
    ),
    (
        "apps/desktop/src-tauri/src/daemon/client.rs",
        CONDITION,
        "`serving_pid` gives the system's own type",
    ),
    (
        "apps/desktop/src-tauri/src/daemon/mod.rs",
        CONDITION,
        "where Kyra's folder is on Windows",
    ),
    (
        "apps/desktop/src-tauri/src/lifecycle.rs",
        CONDITION,
        "the person's shell",
    ),
    (
        "apps/desktop/src-tauri/src/menu.rs",
        CONDITION,
        "the menu of Windows, and its Copy and Paste",
    ),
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
        "apps/desktop/src-tauri/src/lib.rs",
        "target_os",
        "what GTK leaves undone in the window, on Linux alone",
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
        "crates/kyra-protocol/src/lib.rs",
        CONDITION,
        "how a shell of Windows is named",
    ),
    (
        "crates/kyra-sessiond/src/paths.rs",
        "target_os",
        "where Kyra's folder is",
    ),
    (
        "crates/kyra-sessiond/src/pty/mod.rs",
        CONDITION,
        "one of two adapters",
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
        let entry = entry.expect("entry");
        // What the Finder leaves there is no crate.
        if entry.path().join("src").is_dir() {
            sources.push(format!(
                "crates/{}/src",
                entry.file_name().to_string_lossy()
            ));
        }
    }
    let mut files = Vec::new();
    for folder in &sources {
        rust_files(&root, folder, &mut files);
    }
    assert!(!files.is_empty(), "no file read under {}", root.display());

    // The first line of each mark in each file.
    let mut found = BTreeMap::new();
    for file in &files {
        let text = fs::read_to_string(root.join(file)).expect("source");
        for (mark, line) in marks(&text) {
            found.entry((file.as_str(), mark)).or_insert(line);
        }
    }

    let unexpected: Vec<_> = found
        .iter()
        .filter(|&(&(file, mark), _)| {
            !FOLDERS.iter().any(|&(folder, _)| file.starts_with(folder))
                && !FILES.iter().any(|&(f, m, _)| (f, m) == (file, mark))
        })
        .map(|((file, mark), line)| format!("{file}:{line}: {mark}"))
        .collect();
    assert!(
        unexpected.is_empty(),
        "code for one system outside its place: {unexpected:?}\n\
         Move it to `kyra-os`, or write the file in this test's list with its reason."
    );

    let folders = FOLDERS
        .iter()
        .filter(|&&(folder, _)| !found.keys().any(|&(file, _)| file.starts_with(folder)))
        .copied();
    let listed = FILES
        .iter()
        .filter(|&&(file, mark, _)| !found.contains_key(&(file, mark)))
        .map(|&(file, _, why)| (file, why));
    let unneeded: Vec<_> = folders.chain(listed).collect();
    assert!(
        unneeded.is_empty(),
        "nothing for one system there any more, so take it out of the list: {unneeded:?}"
    );
}

/// The marks in `text` and the line of each, but for those of its modules of tests, which may ask what they like of
/// their system.
fn marks(text: &str) -> Vec<(&'static str, usize)> {
    let mut found = Vec::new();
    let code = without_tests(text);
    for (at, line) in code.lines().enumerate() {
        let words = WORDS.iter().filter(|&&word| line.contains(word));
        found.extend(words.map(|&word| (word, at + 1)));
        if line.contains(STD_OS) || has_word(line, "os::") {
            found.push((STD_OS, at + 1));
        }
    }
    for (start, _) in code.match_indices("cfg") {
        let rest = &code[start..];
        let is_one = ["cfg(", "cfg!(", "cfg_attr("]
            .iter()
            .any(|open| rest.starts_with(open));
        if is_one
            && ["unix", "windows"]
                .iter()
                .any(|word| has_word(&condition(rest), word))
        {
            found.push((CONDITION, code[..start].matches('\n').count() + 1));
        }
    }
    found
}

/// `text` with the lines of each `#[cfg(test)] mod … { … }` empty, up to its closing brace in the first column.
fn without_tests(text: &str) -> String {
    let mut code = String::new();
    let mut lines = text.lines().peekable();
    let mut inside = false;
    while let Some(line) = lines.next() {
        let opens =
            |next: &&str| next.split_whitespace().any(|word| word == "mod") && next.ends_with('{');
        if inside {
            inside = line != "}";
        } else if line == "#[cfg(test)]" && lines.peek().is_some_and(opens) {
            inside = true;
        } else {
            code.push_str(line);
        }
        code.push('\n');
    }
    code
}

/// What is between the first parenthesis of `text` and the one that closes it, without what is in quotes.
fn condition(text: &str) -> String {
    let (mut depth, mut quoted) = (0, false);
    let mut inner = String::new();
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if c == ')' && !quoted && depth == 0 {
            break;
        }
        if depth > 0 && !quoted {
            inner.push(c);
        }
    }
    inner
}

/// Whether `text` has `word`, not as the end or the beginning of a longer name.
fn has_word(text: &str, word: &str) -> bool {
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(is_name) && (word.ends_with(':') || !after.is_some_and(is_name))
    })
}

#[test]
fn every_way_of_writing_for_one_system_is_seen() {
    let ways = [
        (STD_OS, "use std::os::unix::fs::MetadataExt;"),
        (STD_OS, "use std::os::windows::fs::MetadataExt;"),
        (STD_OS, "use std::os::fd::AsRawFd;"),
        (STD_OS, "    let fd: std::os::raw::c_int = 0;"),
        (STD_OS, "use std::os;"),
        (STD_OS, "use std::{fs, os::unix::fs::MetadataExt};"),
        (
            STD_OS,
            "use std::{os::{fd::AsRawFd, unix::fs::MetadataExt}};",
        ),
        (
            STD_OS,
            "use std::{\n    fs,\n    os::unix::fs::MetadataExt,\n};",
        ),
        (CONDITION, "#[cfg(unix)]"),
        (CONDITION, "#[cfg(windows)]"),
        (CONDITION, "#[cfg(not(unix))]"),
        (CONDITION, "#[cfg(not(windows))]"),
        (CONDITION, "    if cfg!(unix) {"),
        (CONDITION, "    if cfg!(windows) {"),
        (CONDITION, "    if cfg!(not(windows)) {"),
        (CONDITION, "#[cfg(all(test, unix))]"),
        (CONDITION, "#[cfg(any(feature = \"a\", not(windows)))]"),
        (
            CONDITION,
            "#[cfg(all(\n    debug_assertions,\n    windows,\n))]",
        ),
        (CONDITION, "#[cfg_attr(windows, path = \"other.rs\")]"),
        ("target_family", "#[cfg(target_family = \"unix\")]"),
        ("target_os", "#[cfg(any(target_os = \"linux\", test))]"),
        ("windows_sys", "use windows_sys::Win32::Foundation::HANDLE;"),
        ("libc::", "    unsafe { libc::getpid() };"),
    ];
    for (mark, code) in ways {
        assert!(marks(code).iter().any(|&(m, _)| m == mark), "{code}");
    }
    let others = [
        "use kyra_os::files::path_in;",
        "#[cfg(test)]",
        "#![cfg_attr(not(debug_assertions), windows_subsystem = \"windows\")]",
        "mod unix;",
        "let windows = config(unix);",
    ];
    for code in others {
        assert_eq!(marks(code), [], "{code}");
    }
}

#[test]
fn only_the_modules_of_tests_are_left_out() {
    let module = "#[cfg(test)]\nmod tests {\n    use std::os::unix::fs::MetadataExt;\n    fn a() {\n    }\n}\n";
    assert_eq!(marks(module), []);
    let after =
        format!("{module}\nfn b() {{\n    libc::getpid();\n}}\n{module}#[cfg(unix)]\nmod c;\n");
    assert_eq!(marks(&after), [("libc::", 9), (CONDITION, 17)]);
    // What is only for the tests and is no module of them is read.
    let alone =
        "#[cfg(test)]\nmod ended;\n\nuse std::os::fd::RawFd;\n#[cfg(test)]\nuse libc::pid_t;\n";
    assert_eq!(marks(alone), [(STD_OS, 4), ("libc::", 6)]);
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
