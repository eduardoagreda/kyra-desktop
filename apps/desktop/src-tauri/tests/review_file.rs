//! One changed file as whole-file diff lines, against real repositories.

use kyra_desktop_lib::review::changes::{base, changes};
use kyra_desktop_lib::review::file::{file_view, inside, FileView, LineKind, WHOLE_FILE_LIMIT};
use kyra_desktop_lib::review::Git;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};

mod common;
use common::repo::{git_in, TestRepo};

fn git() -> Git {
    Git::locate().expect("git is installed")
}

/// What a branch is compared with, as `changes` computes it.
fn base_of(repo: &TestRepo) -> String {
    base(&git(), repo.path()).expect("base").commit
}

fn view_of(repo: &TestRepo, path: &str, old_path: Option<&str>) -> FileView {
    let base = base_of(repo);
    file_view(&git(), repo.path(), &base, path, old_path).expect("file_view")
}

fn lines(view: &FileView) -> Vec<String> {
    let FileView::Text { lines, .. } = view else {
        panic!("not text: {view:?}");
    };
    let number = |n: Option<u32>| n.map_or("-".to_owned(), |n| n.to_string());
    lines
        .iter()
        .map(|l| {
            let kind = match l.kind {
                LineKind::Same => "same",
                LineKind::Add => "add",
                LineKind::Del => "del",
                LineKind::Gap => "gap",
            };
            format!("{kind} {} {} {}", number(l.old), number(l.new), l.text)
        })
        .collect()
}

fn partial(view: &FileView) -> bool {
    match view {
        FileView::Text { partial, .. } => *partial,
        other => panic!("not text: {other:?}"),
    }
}

fn committed(contents: &str) -> TestRepo {
    let repo = TestRepo::new();
    repo.write("f.txt", contents);
    repo.commit("base");
    repo
}

#[test]
fn the_whole_file_comes_back_with_removed_lines_in_place() {
    let repo = committed("a\nb\nc\n");
    repo.write("f.txt", "a\nB\nc\n");
    let view = view_of(&repo, "f.txt", None);
    assert_eq!(
        lines(&view),
        ["same 1 1 a", "del 2 - b", "add - 2 B", "same 3 3 c"]
    );
    assert!(!partial(&view));
}

#[test]
fn an_untracked_file_is_all_added() {
    let repo = committed("a\n");
    repo.write("new.txt", "x\ny\n");
    assert_eq!(
        lines(&view_of(&repo, "new.txt", None)),
        ["add - 1 x", "add - 2 y"]
    );
}

#[test]
fn a_repo_without_commits_shows_its_files_as_added() {
    let repo = TestRepo::new();
    repo.write("new.txt", "x\n");
    repo.git(&["add", "new.txt"]);
    assert_eq!(lines(&view_of(&repo, "new.txt", None)), ["add - 1 x"]);
}

#[test]
fn a_deleted_file_is_all_removed() {
    let repo = committed("a\nb\n");
    fs::remove_file(repo.path().join("f.txt")).expect("rm");
    let view = view_of(&repo, "f.txt", None);
    assert_eq!(lines(&view), ["del 1 - a", "del 2 - b"]);
    assert!(!partial(&view));
}

#[test]
fn a_path_recreated_untracked_after_a_commit_deleted_it_is_a_modification() {
    let repo = committed("a\nb\nc\n");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.git(&["rm", "-q", "f.txt"]);
    repo.commit("drop");
    repo.write("f.txt", "a\nB\nc\n");
    let base = repo.git(&["rev-parse", "main"]);
    let view = file_view(&git(), repo.path(), &base, "f.txt", None).expect("file_view");
    assert_eq!(
        lines(&view),
        ["same 1 1 a", "del 2 - b", "add - 2 B", "same 3 3 c"]
    );
}

#[test]
fn a_renamed_and_edited_file_shows_only_its_edit() {
    let repo = TestRepo::new();
    repo.write("old.txt", "one\ntwo\nthree\nfour\n");
    repo.commit("base");
    repo.git(&["mv", "old.txt", "new.txt"]);
    repo.write("new.txt", "one\nTWO\nthree\nfour\n");
    assert_eq!(
        lines(&view_of(&repo, "new.txt", Some("old.txt"))),
        [
            "same 1 1 one",
            "del 2 - two",
            "add - 2 TWO",
            "same 3 3 three",
            "same 4 4 four"
        ]
    );
}

fn numbered(count: u32) -> String {
    (1..=count).map(|n| format!("row {n}\n")).collect()
}

#[test]
fn a_file_over_the_limit_is_partial_with_a_gap_between_changes() {
    let content = numbered(250_000);
    assert!(content.len() as u64 > WHOLE_FILE_LIMIT);
    let repo = committed(&content);
    let edited = content
        .replace("row 50\n", "ROW 50\n")
        .replace("row 200000\n", "ROW 200000\n");
    repo.write("f.txt", edited);
    let view = view_of(&repo, "f.txt", None);
    assert!(partial(&view));
    let shown = lines(&view);
    let gaps: Vec<usize> = (0..shown.len())
        .filter(|i| shown[*i].starts_with("gap"))
        .collect();
    // Before the first change, between the two, and after the last.
    assert_eq!(gaps.len(), 3, "{shown:?}");
    assert_eq!(gaps[0], 0);
    assert_eq!(gaps[2], shown.len() - 1);
    assert_eq!(shown[1], "same 47 47 row 47");
    assert!(shown.contains(&"del 50 - row 50".to_owned()));
    assert!(shown.contains(&"add - 50 ROW 50".to_owned()));
    assert!(shown.contains(&"add - 200000 ROW 200000".to_owned()));
    assert_eq!(shown[gaps[1] - 1], "same 53 53 row 53");
    assert_eq!(shown[gaps[1] + 1], "same 199997 199997 row 199997");
    assert_eq!(shown[gaps[2] - 1], "same 200003 200003 row 200003");
}

#[test]
fn a_change_at_the_very_end_of_a_big_file_has_no_trailing_gap() {
    let content = numbered(250_000);
    let repo = committed(&content);
    repo.write("f.txt", content.replace("row 250000\n", "ROW 250000\n"));
    let shown = lines(&view_of(&repo, "f.txt", None));
    assert_eq!(shown[0], "gap - - ");
    assert_eq!(shown.last().expect("last"), "add - 250000 ROW 250000");
}

#[test]
fn an_untracked_file_over_the_limit_shows_its_first_lines_and_a_gap() {
    let repo = committed("a\n");
    repo.write("big.txt", numbered(250_000));
    let view = view_of(&repo, "big.txt", None);
    assert!(partial(&view));
    let shown = lines(&view);
    assert_eq!(shown[0], "add - 1 row 1");
    assert_eq!(shown.last().expect("last"), "gap - - ");
    // Whole lines only, and never more than the limit.
    let kept = shown.len() - 1;
    let bytes: usize = (1..=kept).map(|n| format!("row {n}\n").len()).sum();
    assert!(bytes as u64 <= WHOLE_FILE_LIMIT, "{bytes}");
    assert!(shown[kept - 1].starts_with(&format!("add - {kept} row {kept}")));
}

#[test]
fn a_binary_is_binary() {
    let repo = committed("a\n");
    repo.write("tracked.bin", b"\x00\x01\x02");
    repo.commit("bin");
    repo.write("tracked.bin", b"\x00\x01\x03");
    repo.write("untracked.bin", b"\x00\x01");
    assert_eq!(view_of(&repo, "tracked.bin", None), FileView::Binary);
    assert_eq!(view_of(&repo, "untracked.bin", None), FileView::Binary);
    // Text that became binary, and a binary that was deleted.
    repo.write("f.txt", b"a\x00\n");
    assert_eq!(view_of(&repo, "f.txt", None), FileView::Binary);
    fs::remove_file(repo.path().join("tracked.bin")).expect("rm");
    assert_eq!(view_of(&repo, "tracked.bin", None), FileView::Binary);
}

#[test]
fn a_mode_only_change_shows_the_file_unchanged() {
    let repo = committed("a\nb\n");
    let path = repo.path().join("f.txt");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    let view = view_of(&repo, "f.txt", None);
    assert_eq!(lines(&view), ["same 1 1 a", "same 2 2 b"]);
    assert!(!partial(&view));
}

#[test]
fn a_file_that_vanished_and_is_not_in_the_base_is_gone() {
    let repo = committed("a\n");
    assert_eq!(view_of(&repo, "never.txt", None), FileView::Gone);
}

#[test]
fn crlf_and_a_missing_final_newline_do_not_invent_changes() {
    let repo = committed("a\r\nb\r\nc");
    repo.write("f.txt", "a\r\nB\r\nc");
    assert_eq!(
        lines(&view_of(&repo, "f.txt", None)),
        ["same 1 1 a", "del 2 - b", "add - 2 B", "same 3 3 c"]
    );
    // The marker git prints is not a line.
    repo.write("f.txt", "a\r\nb\r\nC");
    assert_eq!(
        lines(&view_of(&repo, "f.txt", None)),
        ["same 1 1 a", "same 2 2 b", "del 3 - c", "add - 3 C"]
    );
}

#[test]
fn text_that_is_not_utf8_is_shown_lossily() {
    let repo = committed("a\n");
    repo.write("f.txt", b"caf\xe9\n");
    assert_eq!(
        lines(&view_of(&repo, "f.txt", None)),
        ["del 1 - a", "add - 1 caf\u{fffd}"]
    );
}

#[test]
fn a_path_outside_the_checkout_is_refused() {
    let repo = committed("a\n");
    let base = base_of(&repo);
    for path in ["../x", "/etc/hosts", "", "a/../b"] {
        let result = file_view(&git(), repo.path(), &base, path, None);
        assert!(result.is_err(), "{path:?} was accepted: {result:?}");
        assert!(inside(repo.path(), path).is_err(), "{path:?}");
    }
    assert_eq!(
        inside(repo.path(), "src/a.ts").expect("inside"),
        repo.path().join("src/a.ts")
    );
    // A file that does not exist yet is still inside.
    assert!(inside(repo.path(), "missing/dir/a.ts").is_ok());
}

#[test]
fn a_symlink_shows_its_target_path_not_the_file_behind_it() {
    let repo = committed("a\n");
    repo.write("real.txt", "content of the real file\n");
    symlink("real.txt", repo.path().join("link")).expect("symlink");
    assert_eq!(lines(&view_of(&repo, "link", None)), ["add - 1 real.txt"]);
    repo.commit("link");
    fs::remove_file(repo.path().join("link")).expect("rm");
    symlink("elsewhere.txt", repo.path().join("link")).expect("symlink");
    assert_eq!(
        lines(&view_of(&repo, "link", None)),
        ["del 1 - real.txt", "add - 1 elsewhere.txt"]
    );
    // A regular file that became a link.
    fs::remove_file(repo.path().join("f.txt")).expect("rm");
    symlink("real.txt", repo.path().join("f.txt")).expect("symlink");
    assert_eq!(
        lines(&view_of(&repo, "f.txt", None)),
        ["del 1 - a", "add - 1 real.txt"]
    );
}

#[test]
fn a_base_or_path_git_could_read_as_an_option_is_refused() {
    let repo = committed("a\n");
    let target = repo.path().join("pwned");
    let output = format!("--output={}", target.display());
    for base in [output.as_str(), "-p", "main", "", "HEAD:f.txt", "abc def"] {
        assert!(
            file_view(&git(), repo.path(), base, "f.txt", None).is_err(),
            "{base:?}"
        );
    }
    assert!(!target.exists());
}

#[test]
fn names_that_start_with_a_dash_open() {
    let repo = committed("a\n");
    for name in ["-x", "--output=x", "-"] {
        repo.write(name, "one\n");
    }
    repo.commit("dashes");
    for name in ["-x", "--output=x", "-"] {
        repo.write(name, "two\n");
        assert_eq!(
            lines(&view_of(&repo, name, None)),
            ["del 1 - one", "add - 1 two"],
            "{name}"
        );
    }
    // Renamed, and recreated untracked.
    repo.git(&["mv", "--", "-x", "-y"]);
    // Not similar enough to be a rename: git lists the new name as added.
    assert_eq!(lines(&view_of(&repo, "-y", Some("-x"))), ["add - 1 two"]);
    repo.git(&["rm", "-q", "--cached", "--", "-"]);
    assert_eq!(
        lines(&view_of(&repo, "-", None)),
        ["del 1 - one", "add - 1 two"]
    );
}

#[test]
fn paths_are_taken_literally() {
    let repo = committed("a\n");
    repo.write("*.ts", "one\n");
    repo.write(":(top)x", "one\n");
    repo.write("a.ts", "decoy\n");
    repo.commit("odd names");
    repo.write("*.ts", "two\n");
    repo.write(":(top)x", "two\n");
    for name in ["*.ts", ":(top)x"] {
        assert_eq!(
            lines(&view_of(&repo, name, None)),
            ["del 1 - one", "add - 1 two"],
            "{name}"
        );
    }
}

#[test]
fn a_view_serializes_the_way_the_ui_reads_it() {
    let repo = committed("a\nb\n");
    repo.write("f.txt", "a\n");
    let json = serde_json::to_value(view_of(&repo, "f.txt", None)).expect("json");
    assert_eq!(
        json,
        serde_json::json!({
            "kind": "text",
            "partial": false,
            "lines": [
                {"kind": "same", "old": 1, "new": 1, "text": "a"},
                {"kind": "del", "old": 2, "new": null, "text": "b"},
            ],
        })
    );
    let gone = serde_json::to_value(FileView::Gone).expect("json");
    assert_eq!(gone, serde_json::json!({"kind": "gone"}));
}

#[test]
fn blank_lines_keep_their_place_and_numbers_even_when_git_is_set_to_hide_them() {
    let repo = TestRepo::new();
    repo.git(&["config", "diff.suppressBlankEmpty", "true"]);
    repo.write("f.txt", "a\n\nb\n\nc\n");
    repo.commit("base");
    repo.write("f.txt", "a\n\nB\n\nc\n");
    assert_eq!(
        lines(&view_of(&repo, "f.txt", None)),
        [
            "same 1 1 a",
            "same 2 2 ",
            "del 3 - b",
            "add - 3 B",
            "same 4 4 ",
            "same 5 5 c"
        ]
    );
}

#[test]
fn a_deleted_file_whose_folder_was_replaced_shows_the_base_as_removed() {
    let repo = TestRepo::new();
    repo.write("d/f", "x\n");
    repo.commit("base");
    fs::remove_dir_all(repo.path().join("d")).expect("rm");
    repo.write("d", "now a file\n");
    assert_eq!(lines(&view_of(&repo, "d/f", None)), ["del 1 - x"]);

    // A link to another folder that has its own `f`: nothing is read through it.
    fs::remove_file(repo.path().join("d")).expect("rm");
    let elsewhere = tempfile::tempdir().expect("tempdir");
    fs::write(elsewhere.path().join("f"), "other\n").expect("write");
    symlink(elsewhere.path(), repo.path().join("d")).expect("symlink");
    assert_eq!(lines(&view_of(&repo, "d/f", None)), ["del 1 - x"]);
    // And a path that is not in the base is just not there.
    assert_eq!(view_of(&repo, "d/other", None), FileView::Gone);
}

#[test]
fn a_base_that_does_not_exist_is_an_error() {
    let repo = committed("a\n");
    for base in ["0123456789abcdef0123456789abcdef01234567", "abc1234"] {
        let result = file_view(&git(), repo.path(), base, "f.txt", None);
        assert!(result.is_err(), "{base}: {result:?}");
        let untracked = file_view(&git(), repo.path(), base, "nope.txt", None);
        assert!(untracked.is_err(), "{base}: {untracked:?}");
    }
}

fn encode_utf16(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xfe, 0xff];
    for unit in text.encode_utf16() {
        bytes.extend(unit.to_be_bytes());
    }
    bytes
}

/// A repository with one commit, to be a submodule.
fn inner_repo() -> std::path::PathBuf {
    let inner = tempfile::tempdir().expect("tempdir").keep();
    git_in(&inner, &["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Kyra Test"),
        ("user.email", "kyra@example.invalid"),
    ] {
        git_in(&inner, &["config", key, value]);
    }
    fs::write(inner.join("s.txt"), "1\n").expect("write");
    git_in(&inner, &["add", "-A"]);
    git_in(&inner, &["commit", "-q", "-m", "one"]);
    inner
}

/// Stages `inner` as the submodule `name` of `outer`.
fn stage_submodule(outer: &TestRepo, inner: &std::path::Path, name: &str) {
    let url = inner.to_str().expect("utf-8").to_owned();
    outer.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        &url,
        name,
    ]);
}

/// Adds a submodule `sub` to `outer` and commits it; returns the submodule's own repository.
fn add_submodule(outer: &TestRepo) -> std::path::PathBuf {
    let inner = inner_repo();
    stage_submodule(outer, &inner, "sub");
    outer.commit("add submodule");
    inner
}

/// Every listed file, read both ways: the view has the list's counts, or is binary where the list has none.
fn assert_view_agrees_with_list(repo: &TestRepo) {
    let git = git();
    let list = changes(&git, repo.path()).expect("changes");
    assert!(!list.files.is_empty());
    for entry in &list.files {
        let view = file_view(
            &git,
            repo.path(),
            &list.base.commit,
            &entry.path,
            entry.old_path.as_deref(),
        )
        .unwrap_or_else(|error| panic!("{}: {error:#}", entry.path));
        match (entry.added, entry.removed, &view) {
            (
                Some(added),
                Some(removed),
                FileView::Text {
                    lines,
                    partial: false,
                },
            ) => {
                let count = |kind| lines.iter().filter(|l| l.kind == kind).count() as u32;
                assert_eq!(
                    (count(LineKind::Add), count(LineKind::Del)),
                    (added, removed),
                    "{}: {lines:?}",
                    entry.path
                );
            }
            // Too big to count here: what matters is that git calls it text.
            (Some(_), Some(_), FileView::Text { partial: true, .. }) => {}
            (None, None, FileView::Binary) => {}
            // The one exception: an empty file has nothing to show, even where git calls its kind binary.
            (
                _,
                _,
                FileView::Text {
                    lines,
                    partial: false,
                },
            ) if lines.is_empty() => {}
            other => panic!("{}: list and view disagree: {other:?}", entry.path),
        }
    }
}

#[test]
fn the_view_agrees_with_the_list_on_every_kind_of_entry() {
    let repo = TestRepo::new();
    for (key, value) in [
        ("filter.drop.clean", "sed /drop/d"),
        ("filter.size.clean", "wc -c"),
        ("core.autocrlf", "true"),
    ] {
        repo.git(&["config", key, value]);
    }
    repo.write(
        ".gitattributes",
        "*.drop filter=drop\n*.size filter=size\n*.u16 text working-tree-encoding=UTF-16\n*.dat diff\n*.nod -diff\n",
    );
    repo.write("m.txt", "a\nb\nc\n");
    repo.write("old.txt", "one\ntwo\nthree\nfour\n");
    repo.write("gone.txt", "g\n");
    repo.write("rec.txt", "r1\nr2\n");
    repo.write("f2l.txt", "plain\n");
    repo.write("w.txt", "a\nb\n");
    repo.write("c.drop", "keep\ndrop1\nkeep2\n");
    repo.write("b.size", b"\x00\x01");
    repo.write("u.u16", encode_utf16("a\nb\n"));
    repo.write("d.dat", b"a\x00\nb\n");
    repo.write("gone.nod", b"x\n");
    repo.write("-dash.txt", "one\n");
    repo.write("*.ts", "one\n");
    repo.write(":(top)x", "one\n");
    repo.write("new\nline.txt", "one\n");
    // For the mode-only changes, pure renames, swaps between file and folder, and empty files.
    repo.write("r.u16", encode_utf16("p\nq\n"));
    repo.write("m.u16", encode_utf16("m\nn\n"));
    repo.write("m.size", b"\x00\x01\x02\x03\x04");
    repo.write("m.dat", b"z\x00\nq\n");
    repo.write("r.nod", "rn1\nrn2\n");
    repo.write("m.nod", "mn\n");
    repo.write("e/f", "ef1\n");
    repo.write("e2/f", "ef2\n");
    repo.write("e3/f", "ef3\n");
    repo.write("n\nl/f", "nl\n");
    repo.write("d", "dd\n");
    repo.write("empty-del", "");
    repo.write("rn", "a1\na2\na3\na4\na5\n");
    repo.write("rf/g", "b1\nb2\nb3\nb4\nb5\n");
    repo.write("vendor/a", "va\n");
    repo.write("vendor/b", "vb\n");
    repo.write("vendor2/a", "va2\n");
    // Over 2 MiB, where git prints no hunk: a mode change or a pure rename.
    repo.write("big.u16", encode_utf16(&numbered(110_000)));
    repo.write("big.size", vec![0u8; 2_200_000]);
    repo.write("lfs.size", vec![1u8; 2_300_000]);
    let mut dat = b"z\x00\n".to_vec();
    dat.extend(numbered(250_000).bytes());
    repo.write("big.dat", dat);
    repo.write("big.nod", numbered(250_000));
    symlink("m.txt", repo.path().join("link")).expect("symlink");
    repo.commit("base");
    let inner = add_submodule(&repo);
    for name in ["sub2", "sub3", "subr"] {
        stage_submodule(&repo, &inner_repo(), name);
    }
    repo.commit("more submodules");
    repo.git(&["checkout", "-q", "-b", "feature"]);

    // Committed on the branch.
    repo.git(&["rm", "-q", "rec.txt"]);
    repo.commit("drop rec");
    // Loose changes.
    repo.write("m.txt", "a\nB\nc\n");
    repo.git(&["mv", "old.txt", "new.txt"]);
    repo.write("new.txt", "one\nTWO\nthree\nfour\n");
    fs::remove_file(repo.path().join("gone.txt")).expect("rm");
    fs::remove_file(repo.path().join("gone.nod")).expect("rm");
    repo.write("rec.txt", "r1\nR2\nr3\n");
    fs::remove_file(repo.path().join("link")).expect("rm");
    symlink("elsewhere", repo.path().join("link")).expect("symlink");
    fs::remove_file(repo.path().join("f2l.txt")).expect("rm");
    symlink("m.txt", repo.path().join("f2l.txt")).expect("symlink");
    repo.write("w.txt", "a\r\nB\r\n");
    repo.write("c.drop", "keep\ndrop1\nkeep2\nkeep3\ndrop4\n");
    repo.write("b.size", b"\x00\x01\x02");
    repo.write("u.u16", encode_utf16("a\nB\n"));
    repo.write("d.dat", b"a\x00\nB\n");
    repo.write("-dash.txt", "two\n");
    repo.write("*.ts", "two\n");
    repo.write(":(top)x", "two\n");
    repo.write("new\nline.txt", "two\n");
    // Git prints no hunk for these.
    for name in ["m.u16", "m.size", "m.dat", "m.nod"] {
        let path = repo.path().join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    repo.git(&["mv", "r.u16", "r2.u16"]);
    repo.git(&["mv", "r.nod", "r2.nod"]);
    // A folder replaced by an untracked file, a staged file, an untracked link; the line "n\nl" is a name with a newline.
    for folder in ["e", "e2", "e3", "n\nl"] {
        fs::remove_dir_all(repo.path().join(folder)).expect("rm");
    }
    repo.write("e", "new\n");
    repo.write("e2", "new2\n");
    repo.git(&["add", "e2"]);
    symlink("m.txt", repo.path().join("e3")).expect("symlink");
    repo.write("n\nl", "swapped\n");
    // A file replaced by a staged folder.
    fs::remove_file(repo.path().join("d")).expect("rm");
    repo.write("d/x", "x1\n");
    repo.write("d/y", "y1\n");
    repo.git(&["add", "d"]);
    // Empty files: deleted, staged, untracked.
    fs::remove_file(repo.path().join("empty-del")).expect("rm");
    repo.write("empty-add", "");
    repo.git(&["add", "empty-add"]);
    repo.write("empty-untracked", "");
    repo.write("empty.nod", "");
    repo.git(&["add", "empty.nod"]);
    repo.write("empty2.nod", "");
    // A name renamed to a path beneath it, and the reverse, each with one edit.
    repo.git(&["mv", "rn", "tmp-rn"]);
    fs::create_dir(repo.path().join("rn")).expect("mkdir");
    repo.git(&["mv", "tmp-rn", "rn/x"]);
    repo.write("rn/x", "a1\na2\nTWO\na4\na5\n");
    repo.git(&["mv", "rf/g", "tmp-rf"]);
    fs::remove_dir(repo.path().join("rf")).expect("rmdir");
    repo.git(&["mv", "tmp-rf", "rf"]);
    repo.write("rf", "b1\nb2\nTWO\nb4\nb5\n");
    // A folder replaced by a submodule; a submodule replaced by a folder, staged and not; a submodule renamed.
    repo.git(&["rm", "-rq", "vendor"]);
    stage_submodule(&repo, &inner_repo(), "vendor");
    fs::remove_dir_all(repo.path().join("vendor2")).expect("rm");
    repo.git(&["rm", "-q", "--cached", "vendor2/a"]);
    stage_submodule(&repo, &inner_repo(), "vendor2");
    repo.git(&["rm", "-qf", "sub2"]);
    repo.write("sub2/f", "folder\n");
    repo.git(&["add", "sub2"]);
    fs::remove_dir_all(repo.path().join("sub3")).expect("rm");
    repo.write("sub3/f", "folder3\n");
    repo.git(&["mv", "subr", "subr2"]);
    // Over 2 MiB with no hunk.
    for name in ["big.u16", "big.size", "big.dat", "big.nod"] {
        let path = repo.path().join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    repo.git(&["mv", "lfs.size", "lfs2.size"]);
    // Staged, new.
    repo.write("s.drop", "keep\ndrop\nkeep2\ndrop2\n");
    repo.write("n.size", b"\x00\x01\x02\x03");
    repo.write("added.nod", b"x\ny\n");
    repo.git(&["add", "s.drop", "n.size", "added.nod"]);
    // Untracked.
    repo.write("untracked.txt", "u1\nu2\n");
    symlink("m.txt", repo.path().join("untracked-link")).expect("symlink");
    // A submodule moved on.
    fs::write(inner.join("s.txt"), "2\n").expect("write");
    git_in(&inner, &["commit", "-q", "-a", "-m", "two"]);
    repo.git(&["-C", "sub", "fetch", "-q"]);
    repo.git(&["-C", "sub", "checkout", "-q", "origin/main"]);
    let listed = changes(&git(), repo.path()).expect("changes");
    for path in [
        "sub",
        "b.size",
        "n.size",
        "added.nod",
        "u.u16",
        "d.dat",
        "rec.txt",
        "r2.u16",
        "m.u16",
        "m.size",
        "m.dat",
        "r2.nod",
        "m.nod",
        "e",
        "e/f",
        "e2",
        "e3",
        "d",
        "n\nl",
        "empty-add",
        "rn/x",
        "rf",
        "vendor",
        "vendor/a",
        "vendor2",
        "sub2/f",
        "subr2",
        "big.u16",
        "big.size",
        "big.dat",
        "big.nod",
        "lfs2.size",
        "empty.nod",
    ] {
        assert!(
            listed.files.iter().any(|f| f.path == path),
            "{path} not listed: {:?}",
            listed
                .files
                .iter()
                .map(|f| (&f.path, f.added, f.removed))
                .collect::<Vec<_>>()
        );
    }
    assert_view_agrees_with_list(&repo);
}

#[test]
fn a_change_three_lines_from_the_end_of_a_big_file_has_no_gap_after_it_and_four_has() {
    let content = numbered(250_000);
    let repo = committed(&content);
    repo.write("f.txt", content.replace("row 249997\n", "ROW\n"));
    let shown = lines(&view_of(&repo, "f.txt", None));
    assert_eq!(shown.last().expect("last"), "same 250000 250000 row 250000");
    repo.write("f.txt", content.replace("row 249996\n", "ROW\n"));
    let shown = lines(&view_of(&repo, "f.txt", None));
    assert_eq!(shown.last().expect("last"), "gap - - ");
}

#[test]
fn a_file_of_exactly_the_limit_is_whole_even_with_two_million_lines() {
    let size = WHOLE_FILE_LIMIT as usize;
    let repo = committed(&"\n".repeat(size));
    repo.write("f.txt", format!("{}x", "\n".repeat(size - 1)));
    let view = view_of(&repo, "f.txt", None);
    assert!(!partial(&view));
    let FileView::Text { lines, .. } = view else {
        panic!("not text");
    };
    assert_eq!(lines.len(), size + 1);
    assert_eq!(lines[0].kind, LineKind::Same);
    assert_eq!(lines[size - 2].kind, LineKind::Same);
    assert_eq!(lines[size - 1].kind, LineKind::Del);
    assert_eq!(lines[size].text, "x");
    assert!(lines.iter().all(|l| l.kind != LineKind::Gap));
}

#[test]
fn a_file_one_byte_over_the_limit_is_partial() {
    let size = WHOLE_FILE_LIMIT as usize;
    let repo = committed(&"\n".repeat(size + 1));
    repo.write("f.txt", format!("{}x", "\n".repeat(size)));
    let view = view_of(&repo, "f.txt", None);
    assert!(partial(&view));
    let shown = lines(&view);
    assert_eq!(shown[0], "gap - - ");
    assert!(shown.len() < 10, "{}", shown.len());
}

#[test]
fn a_path_that_swapped_between_file_and_folder_shows_only_itself() {
    let repo = TestRepo::new();
    repo.write("e/f", "x\n");
    repo.write("n\"q\nl/f", "y\n");
    repo.write("d", "dd\n");
    repo.commit("base");
    fs::remove_dir_all(repo.path().join("e")).expect("rm");
    fs::remove_dir_all(repo.path().join("n\"q\nl")).expect("rm");
    fs::remove_file(repo.path().join("d")).expect("rm");
    repo.write("e", "new\n");
    repo.write("n\"q\nl", "newer\n");
    repo.write("d/x", "1\n");
    repo.write("d/y", "2\n");
    for staged in [false, true] {
        if staged {
            repo.git(&["add", "-A"]);
        }
        assert_eq!(
            lines(&view_of(&repo, "e", None)),
            ["add - 1 new"],
            "{staged}"
        );
        assert_eq!(
            lines(&view_of(&repo, "e/f", None)),
            ["del 1 - x"],
            "{staged}"
        );
        assert_eq!(
            lines(&view_of(&repo, "n\"q\nl", None)),
            ["add - 1 newer"],
            "{staged}"
        );
        assert_eq!(
            lines(&view_of(&repo, "n\"q\nl/f", None)),
            ["del 1 - y"],
            "{staged}"
        );
        assert_eq!(
            lines(&view_of(&repo, "d", None)),
            ["del 1 - dd"],
            "{staged}"
        );
    }
    assert_eq!(lines(&view_of(&repo, "d/x", None)), ["add - 1 1"]);
}

#[test]
fn empty_files_are_text_with_no_lines() {
    let repo = committed("a\n");
    repo.write("empty-del", "");
    repo.commit("empty");
    fs::remove_file(repo.path().join("empty-del")).expect("rm");
    repo.write("empty-add", "");
    repo.git(&["add", "empty-add"]);
    repo.write("empty-untracked", "");
    for name in ["empty-del", "empty-add", "empty-untracked"] {
        assert_eq!(
            view_of(&repo, name, None),
            FileView::Text {
                lines: vec![],
                partial: false
            },
            "{name}"
        );
    }
}

#[test]
fn a_mode_change_or_pure_rename_reads_the_file_as_git_does() {
    let repo = TestRepo::new();
    repo.write(
        ".gitattributes",
        "*.u16 text working-tree-encoding=UTF-16\n*.nod -diff\n",
    );
    repo.write("a.u16", encode_utf16("p\nq\n"));
    repo.write("b.nod", "one\ntwo\n");
    repo.write("c.nod", "three\nfour\n");
    repo.commit("base");
    fs::set_permissions(repo.path().join("a.u16"), fs::Permissions::from_mode(0o755))
        .expect("chmod");
    assert_eq!(
        lines(&view_of(&repo, "a.u16", None)),
        ["same 1 1 p", "same 2 2 q"]
    );
    fs::set_permissions(repo.path().join("b.nod"), fs::Permissions::from_mode(0o755))
        .expect("chmod");
    assert_eq!(view_of(&repo, "b.nod", None), FileView::Binary);
    repo.git(&["mv", "c.nod", "d.nod"]);
    assert_eq!(view_of(&repo, "d.nod", Some("c.nod")), FileView::Binary);
    repo.git(&["mv", "a.u16", "e.u16"]);
    assert_eq!(
        lines(&view_of(&repo, "e.u16", Some("a.u16"))),
        ["same 1 1 p", "same 2 2 q"]
    );
}

#[test]
fn a_view_never_goes_past_the_limit_in_text() {
    let big = numbered(250_000);
    assert!(big.len() as u64 > WHOLE_FILE_LIMIT);
    let repo = committed("a\n");
    repo.write("gone.txt", &big);
    repo.commit("gone");
    fs::remove_file(repo.path().join("gone.txt")).expect("rm");
    repo.write("added.txt", &big);
    repo.git(&["add", "added.txt"]);
    for (name, kind) in [("added.txt", "add"), ("gone.txt", "del")] {
        let view = view_of(&repo, name, None);
        assert!(partial(&view), "{name}");
        let shown = lines(&view);
        assert_eq!(shown.last().expect("last"), "gap - - ", "{name}");
        let kept = &shown[..shown.len() - 1];
        assert!(kept.iter().all(|l| l.starts_with(kind)), "{name}");
        let FileView::Text { lines, .. } = &view else {
            panic!()
        };
        let bytes: usize = lines.iter().map(|l| l.text.len() + 1).sum();
        assert!(bytes as u64 <= WHOLE_FILE_LIMIT, "{name}: {bytes}");
        assert!(kept.len() > 100_000, "{name}: {}", kept.len());
    }
}

#[test]
fn a_name_renamed_to_a_path_beneath_it_keeps_both_halves() {
    let repo = TestRepo::new();
    repo.write("d", "1\n2\n3\n4\n5\n");
    repo.write("e/f", "a\nb\nc\nd\ne\n");
    repo.commit("base");
    repo.git(&["mv", "d", "tmp"]);
    fs::create_dir(repo.path().join("d")).expect("mkdir");
    repo.git(&["mv", "tmp", "d/x"]);
    repo.write("d/x", "1\n2\nTWO\n4\n5\n");
    repo.git(&["mv", "e/f", "tmp2"]);
    fs::remove_dir(repo.path().join("e")).expect("rmdir");
    repo.git(&["mv", "tmp2", "e"]);
    repo.write("e", "a\nb\nC\nd\ne\n");
    assert_eq!(
        lines(&view_of(&repo, "d/x", Some("d"))),
        [
            "same 1 1 1",
            "same 2 2 2",
            "del 3 - 3",
            "add - 3 TWO",
            "same 4 4 4",
            "same 5 5 5"
        ]
    );
    assert_eq!(
        lines(&view_of(&repo, "e", Some("e/f"))),
        [
            "same 1 1 a",
            "same 2 2 b",
            "del 3 - c",
            "add - 3 C",
            "same 4 4 d",
            "same 5 5 e"
        ]
    );
}

#[test]
fn a_folder_and_a_submodule_swapped_show_only_their_own_entry() {
    let repo = TestRepo::new();
    repo.write("vendor/a", "va\n");
    repo.write("vendor/b", "vb\n");
    let inner = inner_repo();
    stage_submodule(&repo, &inner, "mod");
    repo.commit("base");
    let id = git_in(&inner, &["rev-parse", "HEAD"]);
    let commit_line = format!("Subproject commit {id}");

    // A folder replaced by a submodule.
    repo.git(&["rm", "-rq", "vendor"]);
    stage_submodule(&repo, &inner, "vendor");
    assert_eq!(
        lines(&view_of(&repo, "vendor", None)),
        [format!("add - 1 {commit_line}")]
    );
    assert_eq!(lines(&view_of(&repo, "vendor/a", None)), ["del 1 - va"]);

    // A submodule replaced by a folder, staged and then not.
    repo.git(&["rm", "-qf", "mod"]);
    repo.write("mod/f", "folder\n");
    for staged in [true, false] {
        if staged {
            repo.git(&["add", "mod"]);
        }
        assert_eq!(
            lines(&view_of(&repo, "mod", None)),
            [format!("del 1 - {commit_line}")],
            "{staged}"
        );
        assert_eq!(lines(&view_of(&repo, "mod/f", None)), ["add - 1 folder"]);
    }
}

#[test]
fn a_renamed_submodule_shows_its_commit() {
    let repo = TestRepo::new();
    let inner = inner_repo();
    stage_submodule(&repo, &inner, "mod");
    repo.commit("base");
    let id = git_in(&inner, &["rev-parse", "HEAD"]);
    repo.git(&["mv", "mod", "moved"]);
    assert_eq!(
        lines(&view_of(&repo, "moved", Some("mod"))),
        [format!("same 1 1 Subproject commit {id}")]
    );
}

#[test]
fn a_file_in_conflict_during_a_merge_agrees_with_the_list() {
    let repo = TestRepo::new();
    repo.write("u.txt", "k\n");
    repo.write("other.txt", "o\n");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "theirs"]);
    repo.write("u.txt", "theirs\n");
    repo.commit("theirs");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("u.txt", "ours\n");
    repo.commit("ours");
    let merge = std::process::Command::new("git")
        .current_dir(repo.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["merge", "-q", "theirs"])
        .output()
        .expect("git");
    assert!(!merge.status.success());
    assert_view_agrees_with_list(&repo);
}

#[test]
fn a_file_only_touched_shows_unchanged() {
    let repo = committed("a\nb\n");
    let bytes = fs::read(repo.path().join("f.txt")).expect("read");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    repo.write("f.txt", bytes);
    assert_eq!(
        lines(&view_of(&repo, "f.txt", None)),
        ["same 1 1 a", "same 2 2 b"]
    );
}

#[test]
fn a_big_file_git_prints_no_hunk_for_is_read_as_git_does() {
    let repo = TestRepo::new();
    repo.git(&["config", "filter.size.clean", "wc -c"]);
    repo.write(".gitattributes", "*.size filter=size\n");
    repo.write("a.size", vec![0u8; 2_200_000]);
    repo.commit("base");
    fs::set_permissions(
        repo.path().join("a.size"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("chmod");
    // The filter turns it into one line of text: not a binary, and not 2 MiB of lines.
    let view = view_of(&repo, "a.size", None);
    assert_eq!(lines(&view).len(), 1, "{view:?}");
    assert!(lines(&view)[0].starts_with("same 1 1 "));
}
