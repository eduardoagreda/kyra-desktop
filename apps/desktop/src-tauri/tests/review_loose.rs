//! A document found by the path a terminal shows, and read with nothing but that path.
#![cfg(unix)]

use kyra_desktop_lib::review::loose::{find, image, read};
use kyra_desktop_lib::review::WHOLE_FILE_LIMIT;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

mod common;
use common::repo::TestRepo;

/// A folder outside every checkout, with these empty files in it. The path is canonical, as `find` answers.
fn folder(files: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().unwrap();
    for file in files {
        write(&root, file, "");
    }
    (dir, root)
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn a_short_path_is_looked_up_from_the_folder() {
    let (_dir, root) = folder(&["work/docs/a.md", "b.md"]);
    let from = root.join("work");
    let at = |written| find(&from, None, written);
    assert_eq!(at("docs/a.md"), Some(root.join("work/docs/a.md")));
    assert_eq!(at("./docs/a.md"), Some(root.join("work/docs/a.md")));
    assert_eq!(at("../b.md"), Some(root.join("b.md")));
    assert_eq!(at("b.md"), None);
    // Without a folder there is nowhere to look from.
    assert_eq!(find(Path::new(""), None, "../../../README.md"), None);
}

#[test]
fn home_and_absolute_paths_are_taken_as_they_are() {
    let (_dir, root) = folder(&["home/notes/a.md", "work/a.md"]);
    let (from, home) = (root.join("work"), root.join("home"));
    let note = home.join("notes/a.md");
    assert_eq!(find(&from, Some(&home), "~/notes/a.md"), Some(note.clone()));
    assert_eq!(find(&from, None, "~/notes/a.md"), None);
    assert_eq!(find(&from, Some(&home), "~other/notes/a.md"), None);
    assert_eq!(find(&from, None, note.to_str().unwrap()), Some(note));
}

#[test]
fn only_an_existing_md_file_is_found() {
    let (_dir, root) = folder(&["a.txt", "A.MD", "x.md/inner.txt", ".md"]);
    let at = |written| find(&root, None, written);
    assert_eq!(at("missing.md"), None);
    assert_eq!(at("x.md"), None);
    assert_eq!(at("a.txt"), None);
    assert_eq!(at(".md"), None);
    assert_eq!(at(""), None);
    assert_eq!(at("nul\0.md"), None);
    assert_eq!(at("A.MD"), Some(root.join("A.MD")));
}

#[test]
fn an_accent_is_found_in_either_form() {
    let (composed, apart) = ("dise\u{f1}o.md", "disen\u{303}o.md");
    for on_disk in [composed, apart] {
        let (_dir, root) = folder(&[on_disk]);
        for written in [composed, apart] {
            let found = find(&root, None, written).expect("found");
            assert!(read(&found, None).unwrap().is_some());
        }
    }
}

#[test]
fn a_file_without_read_permission_is_found_and_not_read() {
    let (_dir, root) = folder(&["a.md"]);
    let path = root.join("a.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(find(&root, None, "a.md"), Some(path.clone()));
    assert!(read(&path, None).is_err());
}

#[test]
fn a_document_says_its_repo_and_name() {
    let repo = TestRepo::new();
    repo.write("docs/a.md", "# A\n");
    repo.commit("base");
    let wt = repo.worktree("feature").canonicalize().unwrap();
    let doc = read(&wt.join("docs/a.md"), None).unwrap().expect("read");
    let main = repo.path().canonicalize().unwrap();
    assert_eq!(doc.root, wt.to_str().unwrap());
    assert_eq!(doc.name, "docs/a.md");
    assert_eq!(
        doc.repo.as_deref(),
        main.file_name().and_then(|name| name.to_str())
    );
    assert_eq!(doc.text, "# A\n");

    let (_dir, root) = folder(&["notes/b.md"]);
    let doc = read(&root.join("notes/b.md"), None).unwrap().unwrap();
    assert_eq!(doc.repo, None);
    assert_eq!(doc.root, root.join("notes").to_str().unwrap());
    assert_eq!(doc.name, "b.md");
}

#[test]
fn an_unchanged_document_is_not_sent_again() {
    let (_dir, root) = folder(&[]);
    write(&root, "a.md", "one\n");
    let path = root.join("a.md");
    let first = read(&path, None).unwrap().unwrap();
    assert_eq!(read(&path, Some(&first.stamp)).unwrap(), None);
    write(&root, "a.md", "one and two\n");
    let second = read(&path, Some(&first.stamp)).unwrap().expect("changed");
    assert_eq!(second.text, "one and two\n");
    assert_ne!(second.stamp, first.stamp);
}

#[test]
fn only_a_document_is_read() {
    let (_dir, root) = folder(&["a.txt", "x.md/inner.txt"]);
    for bad in ["a.txt", "x.md", "missing.md"] {
        assert!(read(&root.join(bad), None).is_err(), "{bad}");
    }
    assert!(read(Path::new("a.md"), None).is_err());
}

#[test]
fn an_image_outside_the_root_is_not_read() {
    let (_dir, root) = folder(&["notes/a.md", "a.txt"]);
    let png = b"\x89PNG\r\n\x1a\n";
    fs::write(root.join("notes/in.png"), png).unwrap();
    fs::write(root.join("out.png"), png).unwrap();
    let doc = root.join("notes/a.md");
    assert!(image(&doc, "in.png").unwrap().is_some());
    assert_eq!(image(&doc, "../out.png").unwrap(), None);
    assert!(image(&root.join("a.txt"), "out.png").is_err());
}

#[test]
fn a_document_over_the_limit_is_refused_and_not_cut() {
    let (_dir, root) = folder(&[]);
    let limit = WHOLE_FILE_LIMIT as usize;
    write(&root, "fits.md", &"a".repeat(limit));
    write(&root, "big.md", &"a".repeat(limit + 1));
    let fits = read(&root.join("fits.md"), None).unwrap().unwrap();
    assert_eq!(fits.text.len(), limit);
    assert!(read(&root.join("big.md"), None).is_err());
}

#[test]
fn a_binary_file_named_as_a_document_is_refused() {
    let (_dir, root) = folder(&[]);
    fs::write(root.join("a.md"), b"PK\x03\x04\0\0").unwrap();
    assert!(read(&root.join("a.md"), None).is_err());
}
