//! One changed file as whole-file diff lines, against real repositories.

use kyra_desktop_lib::review::changes::base;
use kyra_desktop_lib::review::file::{file_view, inside, FileView, LineKind, WHOLE_FILE_LIMIT};
use kyra_desktop_lib::review::Git;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};

mod common;
use common::repo::TestRepo;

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
    let content = numbered(120_000);
    assert!(content.len() as u64 > WHOLE_FILE_LIMIT);
    let repo = committed(&content);
    let edited = content
        .replace("row 50\n", "ROW 50\n")
        .replace("row 100000\n", "ROW 100000\n");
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
    assert!(shown.contains(&"add - 100000 ROW 100000".to_owned()));
    assert_eq!(shown[gaps[1] - 1], "same 53 53 row 53");
    assert_eq!(shown[gaps[1] + 1], "same 99997 99997 row 99997");
    assert_eq!(shown[gaps[2] - 1], "same 100003 100003 row 100003");
}

#[test]
fn a_change_at_the_very_end_of_a_big_file_has_no_trailing_gap() {
    let content = numbered(120_000);
    let repo = committed(&content);
    repo.write("f.txt", content.replace("row 120000\n", "ROW 120000\n"));
    let shown = lines(&view_of(&repo, "f.txt", None));
    assert_eq!(shown[0], "gap - - ");
    assert_eq!(shown.last().expect("last"), "add - 120000 ROW 120000");
}

#[test]
fn an_untracked_file_over_the_limit_shows_its_first_lines_and_a_gap() {
    let repo = committed("a\n");
    repo.write("big.txt", numbered(200_000));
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
    let outside = tempfile::tempdir().expect("tempdir");
    fs::write(outside.path().join("secret.txt"), "s\n").expect("write");
    symlink(outside.path(), repo.path().join("out")).expect("symlink");
    let base = base_of(&repo);
    for path in ["../x", "/etc/hosts", "", "a/../b", "out/secret.txt"] {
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
    let base = base_of(&repo);
    for path in ["--output=x", "-x", "-"] {
        assert!(file_view(&git(), repo.path(), &base, path, None).is_err());
        assert!(file_view(&git(), repo.path(), &base, "f.txt", Some(path)).is_err());
    }
    assert!(!target.exists());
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
