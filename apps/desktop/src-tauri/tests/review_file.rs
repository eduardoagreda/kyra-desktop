//! One changed file as whole-file diff lines, against real repositories.

use kyra_desktop_lib::review::changes::{base, changes, UNTRACKED_BUDGET};
use kyra_desktop_lib::review::file::{
    file_view, inside, FileView, Line, LineKind, WHOLE_FILE_LIMIT,
};
use kyra_desktop_lib::review::{ChangeKind, ChangedFile, Changes, Git};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};

mod common;
use common::repo::{command, git_in, TestRepo};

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
fn gits_own_folder_is_refused_and_its_neighbours_are_not() {
    let repo = committed("one\n");
    repo.write("sub/.git/config", "secret\n");
    for path in [
        ".git/config",
        ".GIT/config",
        ".Git",
        "sub/.git/config",
        // A Mac's disk may take these for `.git`.
        ".g\u{200c}it/config",
        "\u{feff}.git/config",
        ".gi\u{202e}t\u{206f}/config",
    ] {
        let direct = file_view(&git(), repo.path(), "HEAD", path, None);
        let renamed = file_view(&git(), repo.path(), "HEAD", "new.ts", Some(path));
        for result in [direct, renamed] {
            let error = result.expect_err(path).to_string();
            assert!(error.contains("git's own folder"), "{error}");
        }
    }
    for path in [
        ".gitignore",
        ".gitattributes",
        ".github/a.yml",
        "a.git/b",
        "git/b",
    ] {
        repo.write(path, "# text\n");
        let view = file_view(&git(), repo.path(), "HEAD", path, None).expect(path);
        assert_eq!(lines(&view).len(), 1, "{path}: {view:?}");
    }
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
    // The pairing is the caller's: with no old name the file is new, with one it is compared with it.
    assert_eq!(lines(&view_of(&repo, "-y", None)), ["add - 1 two"]);
    assert_eq!(
        lines(&view_of(&repo, "-y", Some("-x"))),
        ["del 1 - one", "add - 1 two"]
    );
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

/// A repository with one commit, to be a submodule. Its content is its own, and so is its commit id: two with the
/// same id would pair as a rename.
fn inner_repo() -> std::path::PathBuf {
    let inner = tempfile::tempdir().expect("tempdir").keep();
    git_in(&inner, &["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Kyra Test"),
        ("user.email", "kyra@example.invalid"),
    ] {
        git_in(&inner, &["config", key, value]);
    }
    fs::write(inner.join("s.txt"), format!("{}\n", inner.display())).expect("write");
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

/// The lines `<name> <n>` of `range`.
fn rows(name: &str, range: std::ops::RangeInclusive<u32>) -> String {
    range.map(|n| format!("{name} {n}\n")).collect()
}

/// Two blocks around a line of their own, 14 lines. Swapping them reads as 6 lines changed, or as 13, depending on
/// the diff algorithm.
fn two_blocks(first: &str, second: &str) -> String {
    let block = |name: &str| format!("{name}\n").repeat(if name == "a" { 5 } else { 8 });
    format!("{}mid\n{}", block(first), block(second))
}

/// Three names that a diff limited to one of them pairs differently from the whole one; `change_pairing` moves them.
fn write_pairing_base(repo: &TestRepo, dir: &str) {
    repo.write(&format!("{dir}d"), rows("one", 1..=20));
    repo.write(
        &format!("{dir}c"),
        rows("one", 1..=19) + &rows("other", 1..=1),
    );
    repo.write(&format!("{dir}e/f"), rows("two", 1..=20));
    repo.write(&format!("{dir}g/f"), rows("three", 1..=20));
    repo.write(
        &format!("{dir}g/g"),
        rows("three", 1..=17) + &rows("more", 1..=3),
    );
}

fn change_pairing(repo: &TestRepo, dir: &str) {
    let at = |name: &str| format!("{dir}{name}");
    let path = |name: &str| repo.path().join(at(name));
    // `c` moves unchanged beneath the deleted `d`, which it resembles.
    fs::remove_file(path("d")).expect("rm");
    fs::create_dir(path("d")).expect("mkdir");
    repo.git(&["mv", &at("c"), &at("d/x")]);
    // `e/f` moves away unchanged, and a new file `e` resembles it.
    repo.git(&["mv", &at("e/f"), &at("other")]);
    let _ = fs::remove_dir(path("e"));
    repo.write(&at("e"), rows("two", 1..=19) + &rows("fresh", 1..=1));
    // `g/g` moves away unchanged, and `g/f` becomes `g` with edits that bring it closer to `g/g`.
    repo.git(&["mv", &at("g/g"), &at("other2")]);
    repo.git(&["rm", "-q", "--cached", &at("g/f")]);
    fs::remove_dir_all(path("g")).expect("rm");
    repo.write(
        &at("g"),
        rows("three", 1..=17) + &rows("more", 1..=2) + &rows("last", 1..=1),
    );
    repo.git(&["add", &at("d"), &at("e"), &at("g")]);
}

/// How the list describes `path`: its old name and its counts.
fn listed(repo: &TestRepo, path: &str) -> (Option<String>, Option<u32>, Option<u32>) {
    let list = changes(&git(), repo.path()).expect("changes");
    let entry = list.files.into_iter().find(|f| f.path == path);
    let entry = entry.unwrap_or_else(|| panic!("{path} is not listed"));
    (entry.old_path, entry.added, entry.removed)
}

/// `rows`, as the lines of a view in which only one side has them.
fn one_sided(kind: &str, text: &str) -> Vec<String> {
    let numbered = text.lines().zip(1..);
    numbered
        .map(|(line, n)| match kind {
            "add" => format!("add - {n} {line}"),
            _ => format!("del {n} - {line}"),
        })
        .collect()
}

/// Is `entry` untracked and either too big to count or past what the list reads in all?
fn is_uncounted(repo: &TestRepo, list: &Changes, entry: &ChangedFile) -> bool {
    let untracked = repo.git(&["ls-files", "-o", "--exclude-standard"]);
    let is_untracked = |path: &str| untracked.lines().any(|name| name == path);
    let size = |path: &str| repo.path().join(path).metadata().expect("stat").len();
    let read = list.files.iter().map(|f| f.path.as_str()).filter(|path| {
        *path <= entry.path.as_str() && is_untracked(path) && size(path) <= WHOLE_FILE_LIMIT
    });
    let read: u64 = read.map(size).sum();
    is_untracked(&entry.path) && (size(&entry.path) > WHOLE_FILE_LIMIT || read > UNTRACKED_BUDGET)
}

/// Every listed file, read both ways: the view has the list's counts, or is binary where the list has none. Some
/// untracked files are the one kind it lists without counts and the view still reads.
fn assert_view_agrees_with_list(repo: &TestRepo) {
    let git = git();
    let list = changes(&git, repo.path()).expect("changes");
    assert!(!list.files.is_empty());
    for entry in &list.files {
        let view = match file_view(
            &git,
            repo.path(),
            &list.base.commit,
            &entry.path,
            entry.old_path.as_deref(),
        ) {
            Ok(view) => view,
            // Git could not compare it: no counts, and the view says why.
            Err(error) => {
                let text = format!("{error:#}");
                let known = [
                    "a required filter failed",
                    "is not on this computer",
                    "could not read",
                ];
                assert!(known.iter().any(|cause| text.contains(cause)), "{text}");
                assert_eq!((entry.added, entry.removed), (None, None), "{text}");
                continue;
            }
        };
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
            // Too big to count here, but a change is never left out altogether.
            (
                Some(added),
                Some(removed),
                FileView::Text {
                    lines,
                    partial: true,
                },
            ) => {
                let changed = |l: &Line| matches!(l.kind, LineKind::Add | LineKind::Del);
                assert!(
                    added + removed == 0 || lines.iter().any(changed),
                    "{}: +{added} -{removed}, and none of it is shown",
                    entry.path
                );
            }
            (None, None, FileView::Binary) => {}
            (None, None, FileView::Text { .. }) if is_uncounted(repo, &list, entry) => {}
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
        ("diff.alg.algorithm", "patience"),
    ] {
        repo.git(&["config", key, value]);
    }
    repo.write(
        ".gitattributes",
        "*.drop filter=drop\n*.size filter=size\n*.u16 text working-tree-encoding=UTF-16\n*.dat diff\n*.nod -diff\n*.alg diff=alg\n",
    );
    repo.write("m.txt", "a\nb\nc\n");
    // Git keeps the algorithm of the first one's driver for the files after it.
    for name in ["0.alg", "swap.txt"] {
        repo.write(name, two_blocks("a", "b"));
    }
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
    // Renamed with an edit through a filter and an encoding, and renamed as is to a name with other attributes.
    repo.write("ren.drop", format!("drop\n{}", rows("rd", 1..=9)));
    repo.write("ren.u16", encode_utf16(&rows("ru", 1..=9)));
    repo.write("attr.nod", "at1\nat2\n");
    // The old name of a rename, written again.
    repo.write("src.txt", rows("sr", 1..=9));
    // A file that holds, as its last line, the target of the link that replaces it.
    repo.write("f2same.txt", "first\nm.txt");
    for name in ["lost-mode.sh", "lost-x.sh"] {
        repo.write(name, format!("{name}\n"));
        let path = repo.path().join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    repo.write("lost.drop", "keep lost\ndrop\n");
    symlink("m.txt", repo.path().join("lost-link")).expect("symlink");
    repo.write("lost-type", "plain\nm.txt");
    write_pairing_base(&repo, "pair/");
    repo.commit("base");
    let inner = add_submodule(&repo);
    for name in ["sub2", "sub3", "subr", "sub-dirty", "sub-file", "sub-link"] {
        stage_submodule(&repo, &inner_repo(), name);
    }
    repo.commit("more submodules");
    repo.git(&["checkout", "-q", "-b", "feature"]);

    // Committed on the branch.
    repo.git(&["rm", "-q", "rec.txt"]);
    repo.commit("drop rec");
    // Lost by the index and still on disk: as it was, with another mode, through a filter, and as another type.
    for name in [
        "lost-mode.sh",
        "lost-x.sh",
        "lost.drop",
        "lost-link",
        "lost-type",
    ] {
        repo.git(&["rm", "-q", "--cached", name]);
    }
    for (name, mode) in [("lost-mode.sh", 0o644), ("lost.drop", 0o755)] {
        let path = repo.path().join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod");
    }
    fs::remove_file(repo.path().join("lost-type")).expect("rm");
    symlink("m.txt", repo.path().join("lost-type")).expect("symlink");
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
    repo.git(&["mv", "ren.drop", "ren2.drop"]);
    repo.write(
        "ren2.drop",
        format!("drop\n{}drop\nnew\n", rows("rd", 1..=9)),
    );
    repo.git(&["mv", "ren.u16", "ren2.u16"]);
    repo.write("ren2.u16", encode_utf16(&rows("ru", 1..=10)));
    repo.git(&["mv", "attr.nod", "attr.txt"]);
    repo.git(&["mv", "src.txt", "dst.txt"]);
    repo.write("src.txt", rows("sr", 1..=8));
    fs::remove_file(repo.path().join("f2same.txt")).expect("rm");
    symlink("m.txt", repo.path().join("f2same.txt")).expect("symlink");
    change_pairing(&repo, "pair/");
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
    for name in ["0.alg", "swap.txt"] {
        repo.write(name, two_blocks("b", "a"));
    }
    // Submodules the index lost, with an untracked file and link in their place.
    for name in ["sub-file", "sub-link"] {
        repo.git(&["rm", "-q", "--cached", name]);
        fs::remove_dir_all(repo.path().join(name)).expect("rm");
    }
    repo.write("sub-file", "sf1\nsf2\n");
    symlink("m.txt", repo.path().join("sub-link")).expect("symlink");
    // Uncommitted work inside a submodule: on top of the moved commit, and alone.
    repo.write("sub/s.txt", "loose\n");
    repo.write("sub-dirty/s.txt", "loose\n");
    repo.write("sub-dirty/new.txt", "loose\n");
    let listed = changes(&git(), repo.path()).expect("changes");
    for path in ["sub-dirty", "lost-x.sh", "lost-link"] {
        assert!(listed.files.iter().all(|f| f.path != path), "{path}");
    }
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
        "ren2.drop",
        "ren2.u16",
        "attr.txt",
        "src.txt",
        "dst.txt",
        "f2same.txt",
        "pair/d",
        "pair/d/x",
        "pair/e",
        "pair/g",
        "0.alg",
        "swap.txt",
        "sub-file",
        "sub-link",
        "lost-mode.sh",
        "lost.drop",
        "lost-type",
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
fn an_untracked_file_past_the_lists_budget_still_opens() {
    let repo = committed("a\n");
    let content = "x\n".repeat(WHOLE_FILE_LIMIT as usize / 2);
    for n in 0..=UNTRACKED_BUDGET / WHOLE_FILE_LIMIT {
        repo.write(&format!("big{n:03}.txt"), &content);
    }
    repo.write("z.txt", "z\n");
    assert_eq!(listed(&repo, "z.txt"), (None, None, None));
    assert_eq!(lines(&view_of(&repo, "z.txt", None)), ["add - 1 z"]);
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

/// The text of a view as the limit counts it, and whether a gap ends it.
fn size_and_end(view: &FileView) -> (u64, bool) {
    let FileView::Text { lines, .. } = view else {
        panic!("not text: {view:?}");
    };
    let bytes: usize = lines.iter().map(|l| l.text.len() + 1).sum();
    let ends_in_gap = lines.last().is_some_and(|l| l.kind == LineKind::Gap);
    (bytes as u64, ends_in_gap)
}

#[test]
fn git_is_not_read_past_what_a_big_file_can_show() {
    let repo = committed("a\n");
    // About 40 MB.
    let huge = numbered(3_400_000);
    for name in ["gone.txt", "chmod.txt"] {
        repo.write(name, &huge);
    }
    repo.commit("huge");
    fs::remove_file(repo.path().join("gone.txt")).expect("rm");
    let chmod = repo.path().join("chmod.txt");
    fs::set_permissions(&chmod, fs::Permissions::from_mode(0o755)).expect("chmod");
    // A git that keeps a copy of every patch it printed.
    let tmp = tempfile::tempdir().expect("tempdir");
    let (bin, log) = (tmp.path().join("git"), tmp.path().join("printed"));
    let real = git();
    let real = real.bin().display();
    let body = format!(
        "#!/bin/sh\ncase \"$*\" in *' -U'*) '{real}' \"$@\" | tee -a '{}';; *) exec '{real}' \"$@\";; esac\n",
        log.display()
    );
    fs::write(&bin, body).expect("write");
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
    let copying = Git::new(bin, std::time::Duration::from_secs(30));
    for (name, kind) in [("gone.txt", LineKind::Del), ("chmod.txt", LineKind::Same)] {
        fs::write(&log, "").expect("write");
        let view = file_view(&copying, repo.path(), "HEAD", name, None).expect("file_view");
        let printed = fs::metadata(&log).expect("log").len();
        assert!(printed < 5 * WHOLE_FILE_LIMIT, "{name}: {printed}");
        let (bytes, ends_in_gap) = size_and_end(&view);
        assert!(partial(&view) && ends_in_gap, "{name}");
        // As full as whole lines allow.
        assert!(bytes <= WHOLE_FILE_LIMIT + 1, "{name}: {bytes}");
        assert!(bytes > WHOLE_FILE_LIMIT - 100, "{name}: {bytes}");
        let FileView::Text { lines, .. } = view else {
            panic!("not text")
        };
        assert_eq!((lines[0].kind, lines[0].text.as_str()), (kind, "row 1"));
    }
}

#[test]
fn text_that_grows_when_it_is_not_utf8_stays_within_the_limit() {
    let repo = committed("a\n");
    // Each of these bytes is shown as three.
    let line = [&[0xe9; 99][..], b"\n"].concat();
    let under = line.repeat(WHOLE_FILE_LIMIT as usize / 100 - 1);
    repo.write("under.txt", &under);
    repo.write("over.txt", line.repeat(WHOLE_FILE_LIMIT as usize / 100 + 1));
    repo.write("staged.txt", &under);
    repo.write("same.txt", &under);
    repo.git(&["add", "staged.txt", "same.txt"]);
    repo.git(&["commit", "-q", "-m", "same", "same.txt"]);
    let same = repo.path().join("same.txt");
    fs::set_permissions(&same, fs::Permissions::from_mode(0o755)).expect("chmod");
    for name in ["under.txt", "over.txt", "staged.txt", "same.txt"] {
        let view = view_of(&repo, name, None);
        let (bytes, ends_in_gap) = size_and_end(&view);
        assert!(partial(&view) && ends_in_gap, "{name}");
        assert!(bytes <= WHOLE_FILE_LIMIT + 1, "{name}: {bytes}");
    }
    assert_view_agrees_with_list(&repo);
}

#[test]
fn views_agree_with_a_list_that_git_could_not_count_whole() {
    let repo = TestRepo::new();
    let names = [
        "a.txt", "b.x", "c.txt", "d.x", "e.txt", "f.x", "g.txt", "gone.txt",
    ];
    // No file is like another, or git could pair any two.
    let content =
        |name: &str, rows: u32| -> String { (1..=rows).map(|n| format!("{name} {n}\n")).collect() };
    for name in names {
        repo.write(name, content(name, 20));
    }
    repo.commit("base");
    repo.git(&["mv", "e.txt", "moved.txt"]);
    repo.git(&["mv", "f.x", "moved.x"]);
    for (name, old) in [
        ("b.x", "b.x"),
        ("c.txt", "c.txt"),
        ("moved.txt", "e.txt"),
        ("moved.x", "f.x"),
    ] {
        repo.write(name, content(old, 21));
    }
    for name in ["d.x", "g.txt"] {
        repo.git(&["rm", "-q", "--cached", name]);
        repo.write(name, "again\n");
    }
    repo.git(&["rm", "-q", "gone.txt"]);
    let gone = repo.git(&["rev-parse", "HEAD:gone.txt"]);
    let object = format!(".git/objects/{}/{}", &gone[..2], &gone[2..]);
    fs::remove_file(repo.path().join(object)).expect("rm");
    repo.write(".git/info/attributes", "*.x filter=gone\n");
    repo.git(&["config", "filter.gone.clean", "kyra-no-such-tool"]);
    repo.git(&["config", "filter.gone.required", "true"]);
    assert_view_agrees_with_list(&repo);
    let counted = |path: &str| listed(&repo, path);
    assert_eq!(counted("c.txt"), (None, Some(1), Some(0)));
    assert_eq!(counted("g.txt"), (None, Some(1), Some(20)));
    assert_eq!(
        counted("moved.txt"),
        (Some("e.txt".into()), Some(1), Some(0))
    );
    // Git cannot read its new content, so it cannot tell it is a rename.
    assert_eq!(counted("moved.x"), (None, None, None));
    assert_eq!(counted("f.x"), (None, Some(0), Some(20)));
    for name in ["b.x", "d.x", "gone.txt"] {
        assert_eq!(counted(name), (None, None, None), "{name}");
    }
}

#[test]
fn a_view_pairs_renames_as_a_list_made_in_parts_does() {
    let repo = TestRepo::new();
    let content =
        |n: u32, rows: u32| -> String { (1..=rows).map(|row| format!("{n} {row}\n")).collect() };
    for n in 0..40 {
        repo.write(&format!("old{n:02}.y"), content(n, 20));
        repo.write(&format!("bad{n:02}.x"), content(100 + n, 20));
    }
    repo.commit("base");
    for n in 0..40 {
        let (old, new) = (format!("old{n:02}.y"), format!("new{n:02}.y"));
        repo.git(&["mv", &old, &new]);
        repo.write(&new, content(n, 21));
        repo.write(&old, "another file\n");
        repo.write(&format!("bad{n:02}.x"), "b\n");
    }
    // One filter for all, which fails for some: too many to count every file, so the list leaves renames apart.
    repo.write(
        ".git/info/attributes",
        "*.x filter=picky\n*.y filter=picky\n",
    );
    let picky = "f=$(cat; echo .); case \"$f\" in b*) exit 1;; esac; printf %s \"${f%.}\"";
    repo.git(&["config", "filter.picky.clean", picky]);
    repo.git(&["config", "filter.picky.required", "true"]);
    let list = changes(&git(), repo.path()).expect("changes");
    let old = list.files.iter().filter(|f| f.path.starts_with("old"));
    let apart: Vec<_> = old.filter(|f| f.kind == ChangeKind::Modified).collect();
    assert!(!apart.is_empty());
    for file in apart {
        let view = view_of(&repo, &file.path, None);
        let removed = lines(&view)
            .iter()
            .filter(|line| line.starts_with("del"))
            .count();
        assert_eq!(removed, 20, "{}", file.path);
    }
}

#[test]
fn a_hostile_git_config_changes_no_view_whole_or_partial() {
    let repo = TestRepo::new();
    let block = |name: &str| format!("def\n  {name}\nend\n\n");
    let far = numbered(250_000);
    let code = |names: &[&str]| names.iter().map(|name| block(name)).collect::<String>();
    // The added block can be drawn starting at more than one line, and two changes are close but apart.
    let before = code(&["a", "c"]) + &numbered(20);
    let after = code(&["a", "b", "c"]) + &numbered(20).replace("row 5\n", "FIVE\n");
    let after = after.replace("row 15\n", "FIFTEEN\n");
    repo.write("small.rb", &before);
    repo.write("big.rb", before.clone() + &far);
    repo.commit("base");
    repo.write("small.rb", &after);
    repo.write("big.rb", after + &far);
    let views = || ["small.rb", "big.rb"].map(|name| view_of(&repo, name, None));
    let plain = views();
    assert_eq!(plain.each_ref().map(partial), [false, true]);
    let mut changed = Vec::new();
    for (key, value) in [
        ("diff.interHunkContext", "50"),
        ("diff.indentHeuristic", "false"),
        ("diff.context", "0"),
        ("diff.algorithm", "patience"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.noprefix", "true"),
        ("color.ui", "always"),
    ] {
        repo.git(&["config", key, value]);
        if views() != plain {
            changed.push(key);
        }
        repo.git(&["config", "--unset", key]);
    }
    assert_eq!(changed, [""; 0]);
}

/// The kind and numbers of each line, without its text.
fn outline(view: &FileView) -> Vec<String> {
    let first_three = |line: String| line.splitn(4, ' ').take(3).collect::<Vec<_>>().join(" ");
    lines(view).into_iter().map(first_three).collect()
}

#[test]
fn a_change_in_a_file_whose_text_outgrows_the_limit_is_shown_with_its_context() {
    let repo = TestRepo::new();
    // 1.95 MB on disk, and almost three times that as text.
    let rows = |name: &str| -> Vec<u8> {
        let row = |n: u32| [name.as_bytes(), &[0xe9; 90], format!("{n:06}\n").as_bytes()].concat();
        (1..=19_500).flat_map(row).collect()
    };
    for name in ["edit", "old1", "lost"] {
        let content = rows(name);
        assert!((content.len() as u64) < WHOLE_FILE_LIMIT);
        repo.write(name, content);
    }
    repo.commit("base");
    repo.git(&["mv", "old1", "new1"]);
    repo.git(&["rm", "-q", "--cached", "lost"]);
    for (name, old) in [("edit", None), ("new1", Some("old1")), ("lost", None)] {
        repo.write(
            name,
            [rows(old.unwrap_or(name)), b"last\n".to_vec()].concat(),
        );
        let counts = (old.map(str::to_owned), Some(1), Some(0));
        assert_eq!(listed(&repo, name), counts, "{name}");
        let view = view_of(&repo, name, old);
        assert!(partial(&view), "{name}");
        assert_eq!(
            outline(&view),
            [
                "gap - -",
                "same 19498 19498",
                "same 19499 19499",
                "same 19500 19500",
                "add - 19501"
            ],
            "{name}"
        );
    }
    // With lines after the change, a gap says so.
    let mut edited = rows("edit");
    edited.splice(0..0, *b"first\n");
    repo.write("edit", edited);
    assert_eq!(
        outline(&view_of(&repo, "edit", None)),
        ["add - 1", "same 1 2", "same 2 3", "same 3 4", "gap - -"]
    );
    assert_view_agrees_with_list(&repo);
}

#[test]
fn a_line_the_read_limit_cuts_is_never_shown_as_if_it_were_whole() {
    let repo = TestRepo::new();
    let blocks = 90_000;
    repo.write("list.json", "1,\n".repeat(8 * blocks));
    repo.commit("base");
    let block = ["1,\n".repeat(3), "1,\n".repeat(4)].join("2,\n");
    repo.write("list.json", block.repeat(blocks));
    // Git repeats a long key in the header of every hunk, so the headers use up what is read of the patch long before
    // the lines fill the view. Made here, to have the cut fall inside a line.
    let patch = |key: usize| -> Vec<u8> {
        let mut out =
            b":100644 100644 1 0 M\0list.json\0\0diff --git a/list.json b/list.json\n".to_vec();
        for n in 0..blocks {
            let (at, key) = (8 * n + 1, "k".repeat(if n == 0 { key } else { 80 }));
            let same = " 1,\n".repeat(3);
            let hunk = format!("@@ -{at},7 +{at},7 @@ {key}\n{same}-1,\n+2,\n{same}");
            out.extend(hunk.as_bytes());
        }
        out
    };
    let limit = 4 * WHOLE_FILE_LIMIT as usize + 64 * 1024;
    let unmoved = patch(0);
    let added = unmoved[..limit - 1].windows(3).rposition(|w| w == b"\n+2");
    let moved = limit - (added.expect("an added line") + 3);
    let patch = patch(moved);
    assert!(patch[..limit].ends_with(b"\n+2") && patch[limit] == b',');
    let tmp = tempfile::tempdir().expect("tempdir");
    fs::write(tmp.path().join("patch"), patch).expect("write");
    let fake = tmp.path().join("git");
    let body = format!(
        "#!/bin/sh\ncase \"$*\" in *--patch-with-raw*) exec cat '{}';; esac\nexec '{}' \"$@\"\n",
        tmp.path().join("patch").display(),
        git().bin().display()
    );
    fs::write(&fake, body).expect("write");
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
    let fake = Git::new(fake, std::time::Duration::from_secs(10));
    let view = file_view(&fake, repo.path(), &base_of(&repo), "list.json", None).expect("view");
    let FileView::Text { lines, partial } = view else {
        panic!("not text");
    };
    assert!(partial);
    let [.., removed, end] = &lines[..] else {
        panic!("no lines");
    };
    assert_eq!((removed.kind, &removed.text[..]), (LineKind::Del, "1,"));
    assert_eq!(end.kind, LineKind::Gap);
}

#[test]
fn a_change_among_lines_too_long_to_fit_around_it_is_still_shown() {
    let repo = TestRepo::new();
    let long = |n: u32| format!("{n}{}\n", "x".repeat(900_000));
    let wide: String = (1..=4).map(long).collect();
    repo.write("wide.txt", format!("{wide}old\n{wide}"));
    repo.write("one-line.txt", "a".repeat(3_000_000));
    repo.write("end.txt", &wide);
    repo.commit("base");
    repo.write("wide.txt", format!("{wide}new\n{wide}"));
    repo.write("one-line.txt", "b".repeat(9_000_000));
    repo.write("end.txt", format!("{wide}end\n"));
    // Small enough to count, and too long as text.
    repo.write("latin.txt", vec![0xe9; 1_900_000]);
    repo.write("staged.txt", vec![0xe8; 1_900_000]);
    repo.write("huge.txt", "h".repeat(9_000_000));
    repo.git(&["add", "staged.txt", "huge.txt"]);
    repo.write("bundle.js", "b".repeat(3_000_000));
    for (name, expected) in [
        (
            "wide.txt",
            &["gap - -", "del 5 -", "add - 5", "gap - -"][..],
        ),
        ("end.txt", &["gap - -", "add - 5"]),
        // The first part of a change that is too long itself.
        ("one-line.txt", &["del 1 -", "gap - -"]),
        ("latin.txt", &["add - 1", "gap - -"]),
        ("staged.txt", &["add - 1", "gap - -"]),
        // Longer than what is read of a patch, and than what is read of a file.
        ("huge.txt", &["add - 1", "gap - -"]),
        ("bundle.js", &["add - 1", "gap - -"]),
    ] {
        let view = view_of(&repo, name, None);
        assert!(partial(&view), "{name}");
        assert_eq!(outline(&view), expected, "{name}");
        let (bytes, _) = size_and_end(&view);
        assert!(bytes <= WHOLE_FILE_LIMIT + 1, "{name}: {bytes}");
    }
    assert_view_agrees_with_list(&repo);
}

#[test]
fn a_name_replaced_by_a_big_folder_still_shows_only_itself() {
    let repo = committed("a\n");
    repo.write("d", "dd\n");
    repo.commit("d");
    fs::remove_file(repo.path().join("d")).expect("rm");
    for name in ["d/1", "d/2"] {
        repo.write(name, numbered(500_000));
    }
    repo.git(&["add", "d"]);
    assert_eq!(lines(&view_of(&repo, "d", None)), ["del 1 - dd"]);
}

#[test]
fn another_spelling_of_a_path_is_refused() {
    let repo = committed("a\n");
    repo.write("d/f.txt", "a\n");
    repo.commit("d");
    repo.write("f.txt", "b\n");
    let base = base_of(&repo);
    for path in ["./f.txt", "d//f.txt", "d/./f.txt", "d/", "f.txt/", ".", "/"] {
        assert!(inside(repo.path(), path).is_err(), "{path:?}");
        let view = |path, old| file_view(&git(), repo.path(), &base, path, old);
        assert!(view(path, None).is_err(), "{path:?}");
        assert!(view("f.txt", Some(path)).is_err(), "{path:?}");
    }
}

#[test]
fn a_file_that_holds_the_line_of_the_submodule_it_replaced_shares_it() {
    let repo = TestRepo::new();
    let inner = add_submodule(&repo);
    let line = format!(
        "Subproject commit {}",
        git_in(&inner, &["rev-parse", "HEAD"])
    );
    repo.git(&["rm", "-q", "--cached", "sub"]);
    fs::remove_dir_all(repo.path().join("sub")).expect("rm");
    repo.write("sub", format!("before\n{line}\nafter\n"));
    for staged in [false, true] {
        if staged {
            repo.git(&["add", "sub"]);
        }
        assert_eq!(listed(&repo, "sub"), (None, Some(2), Some(0)), "{staged}");
        let expected = [
            "add - 1 before".to_owned(),
            format!("same 1 2 {line}"),
            "add - 3 after".to_owned(),
        ];
        assert_eq!(lines(&view_of(&repo, "sub", None)), expected, "{staged}");
    }
    // And back: the file is in the base, the submodule replaces it.
    repo.git(&["commit", "-q", "-m", "file"]);
    fs::remove_file(repo.path().join("sub")).expect("rm");
    repo.git(&["rm", "-q", "--cached", "sub"]);
    let id = line.rsplit(' ').next().expect("id");
    repo.git(&["update-index", "--add", "--cacheinfo", "160000", id, "sub"]);
    fs::create_dir(repo.path().join("sub")).expect("mkdir");
    assert_eq!(listed(&repo, "sub"), (None, Some(0), Some(2)));
    assert_eq!(
        lines(&view_of(&repo, "sub", None)),
        [
            "del 1 - before".to_owned(),
            format!("same 2 1 {line}"),
            "del 3 - after".to_owned(),
        ]
    );
}

#[test]
fn a_link_to_a_name_with_newlines_that_shares_a_line_with_its_file_is_refused() {
    let repo = TestRepo::new();
    for name in ["shares", "differs"] {
        repo.write(name, "a\nb\nc\n");
    }
    repo.commit("base");
    for (name, target) in [("shares", "b\nx"), ("differs", "y\nx")] {
        fs::remove_file(repo.path().join(name)).expect("rm");
        symlink(target, repo.path().join(name)).expect("symlink");
    }
    let result = file_view(&git(), repo.path(), "HEAD", "shares", None);
    let error = result.expect_err("refused").to_string();
    assert!(error.contains("which lines"), "{error}");
    assert_eq!(listed(&repo, "differs"), (None, Some(2), Some(3)));
    assert_eq!(
        lines(&view_of(&repo, "differs", None)),
        [
            "del 1 - a",
            "del 2 - b",
            "del 3 - c",
            "add - 1 y",
            "add - 2 x"
        ]
    );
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

    // A submodule replaced by a folder, not staged and then staged.
    repo.git(&["rm", "-qf", "mod"]);
    repo.write("mod/f", "folder\n");
    for staged in [false, true] {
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
fn a_repo_with_sha_256_ids_agrees_with_the_list() {
    let repo = TestRepo::with_format("sha256");
    for name in ["f.txt", "lost.txt", "old.txt"] {
        repo.write(name, rows(name, 1..=9));
    }
    repo.commit("base");
    repo.git(&["rm", "-q", "--cached", "lost.txt"]);
    repo.git(&["mv", "old.txt", "new.txt"]);
    for (name, old) in [
        ("f.txt", "f.txt"),
        ("lost.txt", "lost.txt"),
        ("new.txt", "old.txt"),
    ] {
        repo.write(name, rows(old, 1..=10));
        let (_, added, removed) = listed(&repo, name);
        assert_eq!((added, removed), (Some(1), Some(0)), "{name}");
    }
    assert_view_agrees_with_list(&repo);
}

#[test]
fn a_lost_file_that_vanishes_while_it_is_read_shows_the_base_as_removed() {
    let repo = committed("a\n");
    repo.git(&["rm", "-q", "--cached", "f.txt"]);
    repo.write("f.txt", "a\nb\n");
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = tmp.path().join("git");
    let body = format!(
        "#!/bin/sh\n[ -n \"$GIT_INDEX_FILE\" ] && rm -f f.txt\nexec '{}' \"$@\"\n",
        git().bin().display()
    );
    fs::write(&bin, body).expect("write");
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
    let vanishing = Git::new(bin, std::time::Duration::from_secs(10));
    let view = file_view(&vanishing, repo.path(), "HEAD", "f.txt", None).expect("file_view");
    assert_eq!(lines(&view), ["del 1 - a"]);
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
    let merge = command(repo.path())
        .args(["merge", "-q", "theirs"])
        .output()
        .expect("git");
    assert!(!merge.status.success());
    let unmerged = repo.git(&["diff", "--name-only", "--diff-filter=U"]);
    assert_eq!(unmerged, "u.txt");
    // Three markers and their line, around the one that was there.
    assert_eq!(listed(&repo, "u.txt"), (None, Some(4), Some(0)));
    assert_eq!(
        lines(&view_of(&repo, "u.txt", None)),
        [
            "add - 1 <<<<<<< HEAD",
            "same 1 2 ours",
            "add - 3 =======",
            "add - 4 theirs",
            "add - 5 >>>>>>> theirs"
        ]
    );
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

fn pairing_repo() -> TestRepo {
    let repo = TestRepo::new();
    write_pairing_base(&repo, "");
    repo.commit("base");
    change_pairing(&repo, "");
    repo
}

#[test]
fn a_deletion_is_not_paired_with_a_lookalike_beneath_it_that_came_from_elsewhere() {
    let repo = pairing_repo();
    assert_eq!(listed(&repo, "d"), (None, Some(0), Some(20)));
    assert_eq!(
        lines(&view_of(&repo, "d", None)),
        one_sided("del", &rows("one", 1..=20))
    );
}

#[test]
fn a_new_file_is_not_paired_with_a_lookalike_that_went_elsewhere() {
    let repo = pairing_repo();
    assert_eq!(listed(&repo, "e"), (None, Some(20), Some(0)));
    assert_eq!(
        lines(&view_of(&repo, "e", None)),
        one_sided("add", &(rows("two", 1..=19) + &rows("fresh", 1..=1)))
    );
}

#[test]
fn a_rename_is_compared_with_the_old_name_the_list_gives_not_a_closer_one() {
    let repo = pairing_repo();
    assert_eq!(
        listed(&repo, "g"),
        (Some("g/f".to_owned()), Some(3), Some(3))
    );
    let mut expected: Vec<String> = (1..=17)
        .map(|n| format!("same {n} {n} three {n}"))
        .collect();
    expected.extend((18..=20).map(|n| format!("del {n} - three {n}")));
    expected.extend(["add - 18 more 1", "add - 19 more 2", "add - 20 last 1"].map(str::to_owned));
    assert_eq!(lines(&view_of(&repo, "g", Some("g/f"))), expected);
    assert_view_agrees_with_list(&repo);
}

#[test]
fn a_configured_rename_limit_changes_neither_the_list_nor_the_view() {
    let repo = TestRepo::new();
    repo.git(&["config", "diff.renameLimit", "1"]);
    repo.write("d", rows("one", 1..=20));
    repo.write("z", rows("zed", 1..=20));
    repo.commit("base");
    fs::remove_file(repo.path().join("d")).expect("rm");
    fs::remove_file(repo.path().join("z")).expect("rm");
    repo.write("d/x", rows("one", 1..=19));
    repo.write("y", rows("zed", 1..=19));
    repo.git(&["add", "d", "y"]);
    for (new, old) in [("d/x", "d"), ("y", "z")] {
        assert_eq!(listed(&repo, new), (Some(old.to_owned()), Some(0), Some(1)));
    }
    assert_view_agrees_with_list(&repo);
}

#[test]
fn the_old_name_of_a_rename_written_again_is_a_new_file() {
    let repo = committed(&rows("a", 1..=9));
    repo.git(&["mv", "f.txt", "g.txt"]);
    repo.write("f.txt", rows("a", 1..=8));
    assert_eq!(listed(&repo, "f.txt"), (None, Some(8), Some(0)));
    assert_eq!(
        lines(&view_of(&repo, "f.txt", None)),
        one_sided("add", &rows("a", 1..=8))
    );
}

#[test]
fn a_rename_is_read_where_the_list_reads_it_disk_or_index() {
    let repo = TestRepo::new();
    for name in ["sparse", "assumed", "intent", "routes/[...slug]"] {
        repo.write(name, rows(name, 1..=9));
    }
    repo.commit("base");
    for name in ["sparse", "assumed", "routes/[...slug]"] {
        let new = format!("{name}2");
        repo.git(&["mv", name, &new]);
        repo.write(&new, rows(name, 1..=10));
        repo.git(&["add", &new]);
    }
    // Not on disk by the sparse checkout's choice, and edited behind the index's back.
    repo.git(&["update-index", "--skip-worktree", "sparse2"]);
    fs::remove_file(repo.path().join("sparse2")).expect("rm");
    repo.git(&["update-index", "--assume-unchanged", "assumed2"]);
    repo.write("assumed2", "something else\n");
    fs::remove_file(repo.path().join("intent")).expect("rm");
    repo.write("intent2", rows("intent", 1..=10));
    repo.git(&["add", "-N", "intent2"]);
    for name in ["sparse", "assumed", "intent", "routes/[...slug]"] {
        let new = format!("{name}2");
        assert_eq!(
            listed(&repo, &new),
            (Some(name.to_owned()), Some(1), Some(0))
        );
        let mut expected: Vec<String> = (1..=9)
            .map(|n| format!("same {n} {n} {name} {n}"))
            .collect();
        expected.push(format!("add - 10 {name} 10"));
        assert_eq!(lines(&view_of(&repo, &new, Some(name))), expected);
    }
}

#[test]
fn an_old_name_that_is_not_in_the_base_is_an_error() {
    let repo = committed("a\n");
    repo.write("new.txt", "a\n");
    repo.git(&["add", "new.txt"]);
    let base = base_of(&repo);
    let result = file_view(&git(), repo.path(), &base, "new.txt", Some("never.txt"));
    assert!(result.is_err(), "{result:?}");
}

#[test]
fn a_file_and_a_link_that_replaced_it_share_a_line_the_way_the_list_counts_it() {
    let repo = TestRepo::new();
    repo.write("plain", "target");
    repo.write("longer", "a\ntarget");
    symlink("target", repo.path().join("link")).expect("symlink");
    repo.commit("base");
    for name in ["plain", "longer", "link"] {
        fs::remove_file(repo.path().join(name)).expect("rm");
    }
    symlink("target", repo.path().join("plain")).expect("symlink");
    symlink("target", repo.path().join("longer")).expect("symlink");
    repo.write("link", "b\ntarget");
    assert_eq!(listed(&repo, "plain"), (None, Some(0), Some(0)));
    assert_eq!(lines(&view_of(&repo, "plain", None)), ["same 1 1 target"]);
    assert_eq!(listed(&repo, "longer"), (None, Some(0), Some(1)));
    assert_eq!(
        lines(&view_of(&repo, "longer", None)),
        ["del 1 - a", "same 2 1 target"]
    );
    assert_eq!(listed(&repo, "link"), (None, Some(1), Some(0)));
    assert_eq!(
        lines(&view_of(&repo, "link", None)),
        ["add - 1 b", "same 1 2 target"]
    );
}

#[test]
fn a_binary_the_list_has_no_counts_for_is_binary_even_when_git_prints_no_sign_of_it() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", "*.nod -diff\n");
    repo.write("a.nod", "one\ntwo\n");
    for name in ["link.nod", "again.nod"] {
        symlink("target", repo.path().join(name)).expect("symlink");
    }
    repo.commit("base");
    // Renamed as is: only the old name says binary.
    repo.git(&["mv", "a.nod", "b.txt"]);
    // Links that became empty files, one of them no longer in the index.
    repo.git(&["rm", "-q", "--cached", "again.nod"]);
    for name in ["link.nod", "again.nod"] {
        fs::remove_file(repo.path().join(name)).expect("rm");
        repo.write(name, "");
    }
    for (name, old) in [
        ("b.txt", Some("a.nod")),
        ("link.nod", None),
        ("again.nod", None),
    ] {
        assert_eq!(listed(&repo, name), (old.map(str::to_owned), None, None));
        assert_eq!(view_of(&repo, name, old), FileView::Binary, "{name}");
    }
}

#[test]
fn a_recreated_file_with_only_a_new_mode_is_read_as_git_does() {
    let repo = TestRepo::new();
    repo.git(&["config", "filter.drop.clean", "sed /drop/d"]);
    repo.write(".gitattributes", "*.drop filter=drop\n*.nod -diff\n");
    repo.write("a.drop", "keep\ndrop\nkeep2\n");
    repo.write("a.nod", "one\n");
    repo.commit("base");
    for name in ["a.drop", "a.nod"] {
        repo.git(&["rm", "-q", "--cached", name]);
        fs::set_permissions(repo.path().join(name), fs::Permissions::from_mode(0o755))
            .expect("chmod");
    }
    assert_eq!(listed(&repo, "a.drop"), (None, Some(0), Some(0)));
    assert_eq!(
        lines(&view_of(&repo, "a.drop", None)),
        ["same 1 1 keep", "same 2 2 keep2"]
    );
    assert_eq!(listed(&repo, "a.nod"), (None, None, None));
    assert_eq!(view_of(&repo, "a.nod", None), FileView::Binary);
    // A link in the place of a file git calls binary has no counts, in the index or lost by it.
    fs::remove_file(repo.path().join("a.nod")).expect("rm");
    symlink("target", repo.path().join("a.nod")).expect("symlink");
    for staged in [false, true] {
        if staged {
            repo.git(&["add", "a.nod"]);
        }
        assert_eq!(listed(&repo, "a.nod"), (None, None, None), "{staged}");
        assert_eq!(view_of(&repo, "a.nod", None), FileView::Binary, "{staged}");
    }
}

#[test]
fn a_file_renamed_out_of_a_filter_shows_what_the_base_holds() {
    let repo = TestRepo::new();
    repo.git(&["config", "filter.drop.clean", "sed /drop/d"]);
    repo.write(".gitattributes", "*.drop filter=drop\n");
    repo.write("a.drop", "keep\ndrop\nkeep2\n");
    repo.commit("base");
    // Git takes the renamed file for untouched: it is older than the index, and only its inode time moved.
    repo.git(&["config", "core.trustctime", "false"]);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    repo.write("other.txt", "o\n");
    repo.git(&["add", "other.txt"]);
    repo.git(&["mv", "a.drop", "b.txt"]);
    assert_eq!(
        listed(&repo, "b.txt"),
        (Some("a.drop".to_owned()), Some(0), Some(0))
    );
    assert_eq!(
        lines(&view_of(&repo, "b.txt", Some("a.drop"))),
        ["same 1 1 keep", "same 2 2 keep2"]
    );
}

#[test]
fn a_configured_diff_algorithm_changes_neither_the_list_nor_the_view() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", "*.alg diff=alg\n");
    for name in ["0.alg", "again.alg", "old.alg", "swap.txt"] {
        repo.write(name, two_blocks("a", "b") + &rows(name, 1..=40));
    }
    repo.commit("base");
    repo.git(&["mv", "old.alg", "new.txt"]);
    repo.git(&["rm", "-q", "--cached", "again.alg"]);
    for (name, old) in [
        ("0.alg", "0.alg"),
        ("again.alg", "again.alg"),
        ("new.txt", "old.alg"),
        ("swap.txt", "swap.txt"),
    ] {
        repo.write(name, two_blocks("b", "a") + &rows(old, 1..=40));
    }
    repo.git(&["add", "-N", "new.txt"]);
    for key in ["diff.alg.algorithm", "diff.algorithm"] {
        repo.git(&["config", key, "patience"]);
        for name in ["0.alg", "again.alg", "new.txt", "swap.txt"] {
            let (_, added, removed) = listed(&repo, name);
            assert_eq!((added, removed), (Some(6), Some(6)), "{key}: {name}");
        }
        assert_view_agrees_with_list(&repo);
    }
}

#[test]
fn a_file_in_the_place_of_a_submodule_the_index_lost_is_compared_with_its_commit() {
    let repo = TestRepo::new();
    let inner = add_submodule(&repo);
    let id = git_in(&inner, &["rev-parse", "HEAD"]);
    repo.git(&["rm", "-q", "--cached", "sub"]);
    fs::remove_dir_all(repo.path().join("sub")).expect("rm");
    repo.write("sub", "one\ntwo\n");
    assert_eq!(listed(&repo, "sub"), (None, Some(2), Some(1)));
    assert_eq!(
        lines(&view_of(&repo, "sub", None)),
        [
            format!("del 1 - Subproject commit {id}"),
            "add - 1 one".to_owned(),
            "add - 2 two".to_owned()
        ]
    );
    assert_view_agrees_with_list(&repo);
}

#[test]
fn an_accent_stored_apart_from_its_letter_opens() {
    let repo = TestRepo::new();
    let (name, renamed) = ("cafe\u{301}.txt", "the\u{301}.txt");
    repo.git(&["config", "core.precomposeunicode", "false"]);
    repo.write(name, rows("a", 1..=9));
    repo.commit("base");
    repo.git(&["config", "core.precomposeunicode", "true"]);
    repo.write(name, rows("a", 1..=10));
    assert_eq!(listed(&repo, name), (None, Some(1), Some(0)));
    assert_eq!(
        lines(&view_of(&repo, name, None)).last().expect("last"),
        "add - 10 a 10"
    );
    repo.git(&["config", "core.precomposeunicode", "false"]);
    repo.git(&["mv", name, renamed]);
    repo.git(&["config", "core.precomposeunicode", "true"]);
    assert_eq!(
        listed(&repo, renamed),
        (Some(name.to_owned()), Some(1), Some(0))
    );
    assert_eq!(lines(&view_of(&repo, renamed, Some(name))).len(), 10);
}

#[test]
fn work_inside_a_submodule_is_not_a_change_of_this_repo_but_its_commit_is() {
    let repo = TestRepo::new();
    repo.write("f.txt", "a\n");
    let inner = add_submodule(&repo);
    let old = git_in(&inner, &["rev-parse", "HEAD"]);
    repo.write("sub/s.txt", "loose\n");
    repo.write("sub/new.txt", "loose\n");
    assert_eq!(changes(&git(), repo.path()).expect("changes").files, []);
    assert_eq!(
        lines(&view_of(&repo, "sub", None)),
        [format!("same 1 1 Subproject commit {old}")]
    );
    // A commit inside it, with loose work left on top.
    repo.git(&["-C", "sub", "add", "s.txt"]);
    repo.git(&[
        "-C",
        "sub",
        "-c",
        "user.name=Kyra Test",
        "-c",
        "user.email=kyra@example.invalid",
        "commit",
        "-q",
        "-m",
        "two",
    ]);
    let new = repo.git(&["-C", "sub", "rev-parse", "HEAD"]);
    repo.write("sub/s.txt", "more\n");
    assert_eq!(listed(&repo, "sub"), (None, Some(1), Some(1)));
    assert_eq!(
        lines(&view_of(&repo, "sub", None)),
        [
            format!("del 1 - Subproject commit {old}"),
            format!("add - 1 Subproject commit {new}")
        ]
    );
}

#[test]
fn a_name_that_is_not_utf8_is_an_error_rather_than_gone() {
    let repo = TestRepo::new();
    // Such a name cannot exist on a Mac's disk, but a commit made elsewhere can hold it.
    repo.commit_names(&[b"caf\xe9"]);
    assert_eq!(listed(&repo, "caf\u{fffd}"), (None, Some(0), Some(1)));
    let result = file_view(&git(), repo.path(), "HEAD", "caf\u{fffd}", None);
    assert!(result.is_err(), "{result:?}");
}
