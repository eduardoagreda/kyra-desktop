//! The git runner and the list of a branch's changes, against real repositories and fake `git` binaries.

use kyra_desktop_lib::review::changes::{base, changes, UNTRACKED_BUDGET};
use kyra_desktop_lib::review::file::file_view;
use kyra_desktop_lib::review::{Base, ChangeKind, ChangedFile, Changes, FileView, Git, LineKind};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod common;
use common::repo::{command, git_in, TestRepo};
use common::{alive, wait_for};

fn git() -> Git {
    Git::locate().expect("git is installed")
}

fn changes_of(repo: &TestRepo) -> Changes {
    changes(&git(), repo.path()).expect("changes")
}

fn file<'a>(list: &'a Changes, path: &str) -> &'a ChangedFile {
    list.files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("{path} is not listed: {:?}", list.files))
}

fn paths(list: &Changes) -> Vec<&str> {
    list.files.iter().map(|f| f.path.as_str()).collect()
}

/// `main` with `b.ts` committed, then a branch `feature` checked out.
fn branch_repo() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("b.ts", "one\n");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

#[test]
fn a_branch_lists_its_commits_and_its_loose_changes_apart() {
    let repo = branch_repo();
    repo.write("a.ts", "x\ny\n");
    repo.commit("add a");
    repo.write("b.ts", "one\ntwo\n");
    repo.write("c.ts", "z\n");
    let list = changes_of(&repo);
    assert_eq!(list.base.label.as_deref(), Some("main"));
    assert_eq!(paths(&list), ["a.ts", "b.ts", "c.ts"]);
    let (a, b, c) = (
        file(&list, "a.ts"),
        file(&list, "b.ts"),
        file(&list, "c.ts"),
    );
    assert_eq!(
        (a.uncommitted, b.uncommitted, c.uncommitted),
        (false, true, true)
    );
    assert_eq!(
        (a.kind, b.kind, c.kind),
        (ChangeKind::Added, ChangeKind::Modified, ChangeKind::Added)
    );
    assert_eq!((a.added, a.removed), (Some(2), Some(0)));
    assert_eq!((b.added, b.removed), (Some(1), Some(0)));
    assert_eq!((c.added, c.removed), (Some(1), Some(0)));
    assert!(a.stamp.contains(':') && c.stamp.contains(':'));
}

#[test]
fn a_file_with_commits_and_loose_changes_is_listed_once_as_uncommitted() {
    let repo = branch_repo();
    repo.write("b.ts", "one\ntwo\n");
    repo.commit("edit b");
    repo.write("b.ts", "one\ntwo\nthree\n");
    let list = changes_of(&repo);
    assert_eq!(paths(&list), ["b.ts"]);
    let b = file(&list, "b.ts");
    assert!(b.uncommitted);
    assert_eq!(
        (b.added, b.removed),
        (Some(2), Some(0)),
        "counts are against the base"
    );
}

#[test]
fn deleted_and_renamed_files_keep_their_kind_and_old_path() {
    let repo = TestRepo::new();
    let text: String = (0..20).map(|n| format!("line {n}\n")).collect();
    repo.write("gone.txt", "bye\n");
    repo.write("old.txt", &text);
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.git(&["rm", "-q", "gone.txt"]);
    fs::create_dir(repo.path().join("dir name")).expect("mkdir");
    repo.git(&["mv", "old.txt", "dir name/new.txt"]);
    repo.commit("rework");
    let list = changes_of(&repo);
    let gone = file(&list, "gone.txt");
    assert_eq!(
        (gone.kind, gone.old_path.as_deref()),
        (ChangeKind::Deleted, None)
    );
    assert_eq!((gone.added, gone.removed), (Some(0), Some(1)));
    assert_eq!(gone.stamp, "gone");
    let renamed = file(&list, "dir name/new.txt");
    assert_eq!(renamed.kind, ChangeKind::Renamed);
    assert_eq!(renamed.old_path.as_deref(), Some("old.txt"));
    assert_eq!((renamed.added, renamed.removed), (Some(0), Some(0)));
    assert!(!list.files.iter().any(|f| f.path == "old.txt"));
}

#[test]
fn a_binary_has_no_counts() {
    let repo = branch_repo();
    repo.write("img.bin", [0u8, 159, 146, 150, 0, 1]);
    repo.commit("binary");
    repo.write("loose.bin", [0u8, 1, 2, 3]);
    let list = changes_of(&repo);
    for name in ["img.bin", "loose.bin"] {
        let f = file(&list, name);
        assert_eq!((f.added, f.removed), (None, None), "{name}");
    }
}

#[test]
fn origin_head_wins_over_main() {
    let repo = TestRepo::new();
    repo.write("b.ts", "one\n");
    repo.commit("base");
    let repo = repo.with_origin();
    repo.git(&["branch", "001"]);
    repo.git(&["push", "-q", "origin", "main", "001"]);
    repo.git(&["remote", "set-head", "origin", "001"]);
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("f.ts", "f\n");
    repo.commit("feature");
    let found = base(&git(), repo.path()).expect("base");
    assert_eq!(found.label.as_deref(), Some("origin/001"));
    assert_eq!(found.commit, repo.git(&["rev-parse", "HEAD~1"]));
}

#[test]
fn a_dangling_origin_head_falls_through_to_the_next_candidate() {
    let repo = TestRepo::new();
    repo.write("a.ts", "a\n");
    repo.commit("base");
    let repo = repo.with_origin();
    repo.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/gone",
    ]);
    repo.git(&["checkout", "-q", "-b", "feature"]);
    let found = base(&git(), repo.path()).expect("base");
    assert_eq!(found.label.as_deref(), Some("origin/main"));
}

#[test]
fn without_a_remote_a_branch_compares_with_local_main() {
    let repo = branch_repo();
    repo.write("f.ts", "f\n");
    repo.commit("feature");
    let found = base(&git(), repo.path()).expect("base");
    assert_eq!(found.label.as_deref(), Some("main"));
    assert_eq!(found.commit, repo.git(&["rev-parse", "main"]));
}

#[test]
fn on_main_without_a_remote_only_loose_changes_are_listed() {
    let repo = TestRepo::new();
    repo.write("a.ts", "a\n");
    repo.commit("one");
    repo.write("b.ts", "b\n");
    repo.commit("two");
    repo.write("a.ts", "a\nmore\n");
    let list = changes_of(&repo);
    assert_eq!(
        list.base,
        Base {
            commit: repo.git(&["rev-parse", "HEAD"]),
            label: None,
            unusual: false
        }
    );
    assert_eq!(paths(&list), ["a.ts"]);
    assert!(file(&list, "a.ts").uncommitted);
}

#[test]
fn committing_one_of_two_edits_changes_the_base_and_the_view_but_not_the_stamp() {
    let repo = TestRepo::new();
    let added = |base: &str| {
        let view = file_view(&git(), repo.path(), base, "a.ts", None).expect("file_view");
        let FileView::Text { lines, .. } = view else {
            panic!("{view:?}");
        };
        let added = lines.iter().filter(|line| line.kind == LineKind::Add);
        added.map(|line| line.text.clone()).collect::<Vec<_>>()
    };
    // From a repo without commits on: its base is one that the view takes too.
    repo.write("a.ts", "one\n");
    let empty = changes_of(&repo);
    assert_eq!(added(&empty.base.commit), ["one"]);
    repo.commit("one");
    assert_ne!(changes_of(&repo).base, empty.base);
    repo.write("a.ts", "one\ntwo\n");
    repo.git(&["add", "a.ts"]);
    repo.write("a.ts", "one\ntwo\nthree\n");
    let before = changes_of(&repo);
    assert_eq!(added(&before.base.commit), ["two", "three"]);
    repo.git(&["commit", "-q", "-m", "two"]);
    let after = changes_of(&repo);
    assert_eq!(file(&before, "a.ts").stamp, file(&after, "a.ts").stamp);
    assert_ne!(before.base, after.base);
    assert_eq!(added(&after.base.commit), ["three"]);
}

#[test]
fn on_main_with_a_remote_unpushed_commits_show_against_origin() {
    let repo = TestRepo::new();
    repo.write("a.ts", "a\n");
    repo.commit("pushed");
    let repo = repo.with_origin();
    repo.write("b.ts", "b\n");
    repo.commit("unpushed");
    let list = changes_of(&repo);
    assert_eq!(list.base.label.as_deref(), Some("origin/main"));
    assert_eq!(paths(&list), ["b.ts"]);
    assert!(!file(&list, "b.ts").uncommitted);
}

#[test]
fn a_repo_without_commits_lists_its_files() {
    let repo = TestRepo::new();
    repo.write("staged.txt", "s\n");
    repo.git(&["add", "staged.txt"]);
    repo.write("loose.txt", "l1\nl2\n");
    let list = changes_of(&repo);
    assert_eq!(list.base.label, None);
    assert_eq!(
        list.base.commit,
        repo.git(&["hash-object", "-t", "tree", "/dev/null"])
    );
    assert_eq!(paths(&list), ["loose.txt", "staged.txt"]);
    assert_eq!(file(&list, "staged.txt").added, Some(1));
    assert_eq!(file(&list, "loose.txt").added, Some(2));
    assert!(list
        .files
        .iter()
        .all(|f| f.kind == ChangeKind::Added && f.uncommitted));
}

#[test]
fn names_with_spaces_accents_and_newlines_survive() {
    let repo = branch_repo();
    repo.write("año nuevo.md", "hola\n");
    repo.write("a\nb.txt", "x\n");
    repo.commit("odd names");
    repo.write("a\nb.txt", "x\ny\n");
    repo.write("quote\".txt", "q\n");
    let list = changes_of(&repo);
    assert_eq!(paths(&list), ["a\nb.txt", "año nuevo.md", "quote\".txt"]);
    assert!(file(&list, "a\nb.txt").uncommitted);
    assert!(!file(&list, "año nuevo.md").uncommitted);
    assert_eq!(file(&list, "quote\".txt").kind, ChangeKind::Added);
}

#[test]
fn a_hostile_git_config_changes_nothing() {
    let repo = TestRepo::new();
    repo.write("b.ts", "one\n");
    repo.write("t.ts", "t\n");
    // Two blocks that trade places around a line of their own: the diff algorithms count them differently.
    let (before, after) = (
        "a\n".repeat(5) + "mid\n" + &"b\n".repeat(8),
        "b\n".repeat(8) + "mid\n" + &"a\n".repeat(5),
    );
    for name in ["swap.md", "swap.ts"] {
        repo.write(name, &before);
    }
    // Two edited renames: more than the limit set below compares.
    let moved = |name: &str, lines: u32| -> String {
        (0..lines).map(|n| format!("{name} {n}\n")).collect()
    };
    for name in ["old1", "old2"] {
        repo.write(name, moved(name, 20));
    }
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    for name in ["swap.md", "swap.ts"] {
        repo.write(name, &after);
    }
    repo.write(".gitattributes", "*.ts diff=ts\n");
    repo.write("a.ts", "x\n");
    for (old, new) in [("old1", "new1"), ("old2", "new2")] {
        repo.git(&["mv", old, new]);
        repo.write(new, moved(old, 21));
    }
    repo.commit("add a");
    repo.write("b.ts", "one\ntwo\n");
    touch_without_changing(&repo, "t.ts");
    let plain = changes_of(&repo);
    for (key, value) in [
        ("diff.autoRefreshIndex", "false"),
        ("color.ui", "always"),
        ("diff.noprefix", "true"),
        ("diff.external", "/usr/bin/false"),
        ("diff.ts.textconv", "/usr/bin/false"),
        ("diff.renames", "false"),
        ("diff.renameLimit", "1"),
        ("diff.algorithm", "patience"),
        ("diff.ts.algorithm", "patience"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.orderFile", "/nonexistent"),
        ("status.showUntrackedFiles", "no"),
        ("core.fsmonitor", "/usr/bin/false"),
    ] {
        repo.git(&["config", key, value]);
    }
    touch_without_changing(&repo, "t.ts");
    let hostile = changes_of(&repo);
    // The touch above is a real timestamp change; everything else must match.
    let unstamped = |mut list: Changes| {
        list.files.iter_mut().for_each(|f| f.stamp.clear());
        list
    };
    assert_eq!(unstamped(hostile.clone()), unstamped(plain));
    assert_eq!(
        paths(&hostile),
        [
            ".gitattributes",
            "a.ts",
            "b.ts",
            "new1",
            "new2",
            "swap.md",
            "swap.ts"
        ]
    );
    for (new, old) in [("new1", "old1"), ("new2", "old2")] {
        let renamed = file(&hostile, new);
        assert_eq!(renamed.kind, ChangeKind::Renamed);
        assert_eq!(renamed.old_path.as_deref(), Some(old));
        assert_eq!((renamed.added, renamed.removed), (Some(1), Some(0)));
    }
}

/// Rewrites the same bytes later, so only the timestamp differs from what the index recorded.
fn touch_without_changing(repo: &TestRepo, rel: &str) {
    let bytes = fs::read(repo.path().join(rel)).expect("read");
    std::thread::sleep(Duration::from_millis(1100));
    repo.write(rel, bytes);
}

#[test]
fn reading_changes_leaves_the_index_untouched_and_no_lock() {
    let repo = branch_repo();
    touch_without_changing(&repo, "b.ts");
    let index = repo.path().join(".git/index");
    let stat = |p: &Path| {
        let meta = fs::metadata(p).expect("index");
        (
            fs::read(p).expect("read"),
            meta.modified().expect("mtime"),
            meta.ino(),
        )
    };
    let before = stat(&index);
    let list = changes_of(&repo);
    assert!(stat(&index) == before, "the index was rewritten");
    assert!(!repo.path().join(".git/index.lock").exists());
    assert!(
        list.files.is_empty(),
        "a touched file is no change: {:?}",
        list.files
    );
}

#[test]
fn a_file_deleted_and_recreated_is_modified_with_counts_against_the_base() {
    let repo = TestRepo::new();
    repo.write("f.txt", "a\nb\n");
    repo.write("same.txt", "s\n");
    repo.write("cached.txt", "one\n");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.git(&["rm", "-q", "f.txt", "same.txt"]);
    repo.commit("delete");
    repo.git(&["rm", "--cached", "-q", "cached.txt"]);
    repo.write("f.txt", "a\nb\nc\n");
    repo.write("same.txt", "s\n");
    repo.write("cached.txt", "one\ntwo\nthree\n");
    let list = changes_of(&repo);
    assert_eq!(
        paths(&list),
        ["cached.txt", "f.txt"],
        "identical content is no change"
    );
    for (name, added) in [("f.txt", 1), ("cached.txt", 2)] {
        let f = file(&list, name);
        assert_eq!(
            (f.kind, f.uncommitted),
            (ChangeKind::Modified, true),
            "{name}"
        );
        assert_eq!((f.added, f.removed), (Some(added), Some(0)), "{name}");
        assert_ne!(f.stamp, "gone");
    }
}

#[test]
fn a_file_with_the_name_of_a_submodule_the_index_lost_does_not_take_the_list_down() {
    let repo = TestRepo::new();
    repo.write("other.txt", "o\n");
    repo.commit("base");
    // A submodule is a commit id in the tree; its repository does not have to be there.
    let id = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["update-index", "--add", "--cacheinfo", "160000", &id, "mod"]);
    repo.git(&["commit", "-q", "-m", "submodule"]);
    repo.git(&["rm", "-q", "--cached", "mod"]);
    repo.write("mod", "one\ntwo\n");
    repo.write("other.txt", "O\n");
    let list = changes_of(&repo);
    assert_eq!(paths(&list), ["mod", "other.txt"]);
    let entry = file(&list, "mod");
    assert_eq!(entry.kind, ChangeKind::Modified);
    assert_eq!((entry.added, entry.removed), (Some(2), Some(1)));
    assert!(entry.uncommitted);
}

#[test]
fn a_recreated_file_that_cannot_be_read_is_listed_without_counts() {
    let repo = TestRepo::new();
    repo.write("locked.txt", "one\n");
    repo.write("other.txt", "o\n");
    repo.commit("base");
    repo.git(&["rm", "-q", "--cached", "locked.txt"]);
    let locked = repo.path().join("locked.txt");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
    if fs::File::open(&locked).is_ok() {
        return; // Root reads it all the same.
    }
    repo.write("other.txt", "O\n");
    let list = changes_of(&repo);
    assert_eq!(paths(&list), ["locked.txt", "other.txt"]);
    let entry = file(&list, "locked.txt");
    assert_eq!(entry.kind, ChangeKind::Modified);
    assert_eq!((entry.added, entry.removed), (None, None));
}

/// The real git, after `first` ran in the shell.
fn git_after(dir: &Path, first: &str) -> Git {
    let body = format!("{first}\nexec '{}' \"$@\"", git().bin().display());
    Git::new(script(dir, "git", &body), Duration::from_secs(10))
}

#[test]
fn the_number_of_git_processes_does_not_grow_with_the_files_the_index_lost() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let log = tmp.path().join("log");
    let counting = git_after(tmp.path(), &format!("echo run >> '{}'", log.display()));
    let runs_with = |files: usize| {
        let repo = TestRepo::new();
        for n in 0..files {
            repo.write(&format!("f{n}.txt"), format!("{n}\n"));
        }
        repo.commit("base");
        repo.git(&["rm", "-rq", "--cached", "."]);
        repo.write("f0.txt", "0\nmore\n");
        fs::write(&log, "").expect("write");
        let list = changes(&counting, repo.path()).expect("changes");
        assert_eq!(paths(&list), ["f0.txt"]);
        assert_eq!(file(&list, "f0.txt").added, Some(1));
        fs::read_to_string(&log).expect("log").lines().count()
    };
    assert_eq!(runs_with(1), runs_with(40));
}

#[test]
fn a_recreated_file_keeps_the_mode_and_type_the_base_had() {
    let repo = TestRepo::new();
    let set_mode = |name: &str, mode: u32| {
        fs::set_permissions(repo.path().join(name), fs::Permissions::from_mode(mode))
            .expect("chmod");
    };
    let link = |target: &str, name: &str| {
        let _ = fs::remove_file(repo.path().join(name));
        std::os::unix::fs::symlink(target, repo.path().join(name)).expect("symlink");
    };
    for name in ["same.sh", "lost-x.sh", "got-x.sh"] {
        repo.write(name, format!("{name}\n"));
    }
    set_mode("same.sh", 0o755);
    set_mode("lost-x.sh", 0o755);
    link("target", "same-link");
    link("target", "moved-link");
    repo.commit("base");
    repo.git(&["rm", "-rq", "--cached", "."]);
    set_mode("lost-x.sh", 0o644);
    set_mode("got-x.sh", 0o755);
    link("elsewhere", "moved-link");
    let list = changes_of(&repo);
    assert_eq!(paths(&list), ["got-x.sh", "lost-x.sh", "moved-link"]);
    for (name, count) in [("got-x.sh", 0), ("lost-x.sh", 0), ("moved-link", 1)] {
        let f = file(&list, name);
        assert_eq!(f.kind, ChangeKind::Modified, "{name}");
        assert_eq!((f.added, f.removed), (Some(count), Some(count)), "{name}");
    }
}

/// `lost.txt` is in the base and on disk, with one more line, but not in the index.
fn repo_with_a_lost_file() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("lost.txt", "one\n");
    repo.write("other.txt", "o\n");
    repo.commit("base");
    repo.git(&["rm", "-q", "--cached", "lost.txt"]);
    repo.write("lost.txt", "one\ntwo\n");
    repo.write("other.txt", "O\n");
    repo
}

/// True in the shell of a fake git that was asked to compare the files the index lost.
const COMPARING: &str = "[ -n \"$GIT_INDEX_FILE\" ]";

#[test]
fn a_git_that_fails_while_counting_is_an_error_and_not_a_binary() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = repo_with_a_lost_file();
    let failing = git_after(tmp.path(), &format!("{COMPARING} && exit 9"));
    let error = changes(&failing, repo.path()).expect_err("git failed");
    assert!(error.to_string().contains("git diff"), "{error}");
    // The base's content is missing from the repo: the file is still listed, and not as a binary.
    let id = repo.git(&["rev-parse", "HEAD:lost.txt"]);
    let object = format!(".git/objects/{}/{}", &id[..2], &id[2..]);
    fs::remove_file(repo.path().join(object)).expect("rm");
    let list = changes_of(&repo);
    assert_uncounted(
        &repo,
        &list,
        "lost.txt",
        "part of the history is not on this",
    );
    assert_eq!(counts(&list, "other.txt"), (Some(1), Some(1)));
}

#[test]
fn a_recreated_file_that_vanishes_before_or_while_git_reads_it_is_deleted() {
    for then in ["", "exit 128"] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = repo_with_a_lost_file();
        let lost = repo.path().join("lost.txt");
        let vanishing = git_after(
            tmp.path(),
            &format!(
                "if {COMPARING} && [ -e '{0}' ]; then rm '{0}'; {then}\nfi",
                lost.display()
            ),
        );
        let list = changes(&vanishing, repo.path()).expect("changes");
        assert!(!lost.exists());
        assert_eq!(paths(&list), ["lost.txt", "other.txt"]);
        let f = file(&list, "lost.txt");
        assert_eq!((f.kind, f.stamp.as_str()), (ChangeKind::Deleted, "gone"));
        assert_eq!((f.added, f.removed), (Some(0), Some(1)));
    }
}

#[test]
fn an_untracked_file_whose_folder_became_a_file_since_is_left_out() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = branch_repo();
    repo.write("d/new.txt", "n\n");
    repo.write("stays.txt", "s\n");
    let folder = repo.path().join("d");
    // The last read of the untracked files is done by the time the diff runs.
    let swapping = git_after(
        tmp.path(),
        &format!(
            "case \"$*\" in *' diff '*) rm -rf '{0}'; echo x > '{0}';; esac",
            folder.display()
        ),
    );
    let list = changes(&swapping, repo.path()).expect("changes");
    assert_eq!(paths(&list), ["stays.txt"]);
}

#[test]
fn comparing_lost_files_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = repo_with_a_lost_file();
    // Both would run or write in the repo if the index were git's to write.
    repo.git(&["config", "core.splitIndex", "true"]);
    let hook = script(
        &repo.path().join(".git/hooks"),
        "post-index-change",
        "touch .git/hook-ran",
    );
    assert!(hook.exists());
    let seen = tmp.path().join("seen");
    let noting = git_after(
        tmp.path(),
        &format!(
            "{COMPARING} && echo \"$GIT_INDEX_FILE\" > '{}'",
            seen.display()
        ),
    );
    let before = tree(&repo.path().join(".git"));
    let list = changes(&noting, repo.path()).expect("changes");
    assert_eq!(file(&list, "lost.txt").added, Some(1));
    assert!(before == tree(&repo.path().join(".git")));
    let index = fs::read_to_string(seen).expect("an index of its own");
    let index = Path::new(index.trim());
    assert!(!index.starts_with(repo.path()) && !index.exists());
}

/// Every file under `dir` with its size and time.
fn tree(dir: &Path) -> Vec<(PathBuf, u64, i64, i64)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        let meta = fs::symlink_metadata(&path).expect("stat");
        if meta.is_dir() {
            found.extend(tree(&path));
        } else {
            found.push((path, meta.len(), meta.mtime(), meta.mtime_nsec()));
        }
    }
    found.sort();
    found
}

#[test]
fn a_repo_with_sha_256_ids_is_read_the_same() {
    let repo = TestRepo::with_format("sha256");
    repo.write("f.txt", "a\n");
    repo.write("lost.txt", "one\n");
    repo.write("same.txt", "s\n");
    let list = changes_of(&repo);
    assert_eq!(list.base.commit.len(), 64, "the empty tree");
    assert_eq!(paths(&list), ["f.txt", "lost.txt", "same.txt"]);
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.git(&["rm", "-q", "--cached", "lost.txt", "same.txt"]);
    repo.write("lost.txt", "one\ntwo\n");
    repo.write("f.txt", "a\nb\n");
    repo.git(&["commit", "-q", "-m", "more", "f.txt"]);
    let list = changes_of(&repo);
    assert_eq!(list.base.commit, repo.git(&["rev-parse", "main"]));
    assert_eq!(paths(&list), ["f.txt", "lost.txt"]);
    for name in ["f.txt", "lost.txt"] {
        let f = file(&list, name);
        assert_eq!((f.added, f.removed), (Some(1), Some(0)), "{name}");
    }
}

#[test]
fn past_the_budget_untracked_files_are_listed_in_order_without_counts() {
    let repo = branch_repo();
    let limit = kyra_desktop_lib::review::WHOLE_FILE_LIMIT;
    let whole = (UNTRACKED_BUDGET / limit) as usize;
    let content = "x\n".repeat(limit as usize / 2);
    for n in 0..whole + 2 {
        repo.write(&format!("big{n:03}.txt"), &content);
    }
    repo.write("z.txt", "z\n");
    let list = changes_of(&repo);
    assert_eq!(list.files.len(), whole + 3);
    for (n, f) in list.files.iter().enumerate() {
        let expected = (n < whole).then_some(limit as u32 / 2);
        assert_eq!(f.added, expected, "{}", f.path);
        assert_eq!(f.removed, expected.map(|_| 0), "{}", f.path);
    }
}

#[test]
fn a_branch_that_shares_no_commit_with_main_shows_only_loose_changes() {
    let repo = branch_repo();
    repo.git(&["checkout", "-q", "--orphan", "apart"]);
    repo.commit("another root");
    repo.write("b.ts", "one\ntwo\n");
    let list = changes_of(&repo);
    let only_loose = Base {
        commit: repo.git(&["rev-parse", "HEAD"]),
        label: None,
        unusual: false,
    };
    assert_eq!(list.base, only_loose);
    assert_eq!(paths(&list), ["b.ts"]);
}

#[test]
fn a_git_that_fails_while_finding_the_base_is_an_error_and_not_another_base() {
    let repo = branch_repo();
    for step in ["rev-parse", "symbolic-ref", "merge-base"] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let first = format!("case \"$*\" in *' {step} '*) exit 128;; esac");
        let error = base(&git_after(tmp.path(), &first), repo.path()).expect_err(step);
        assert!(error.to_string().contains(step), "{error}");
    }
}

#[test]
fn names_that_are_not_utf8_stay_apart_even_when_they_look_the_same() {
    let repo = TestRepo::new();
    // A Mac's disk cannot hold them, but a commit made elsewhere can.
    repo.commit_names(&[b"caf\xe8", b"caf\xe9"]);
    let list = changes_of(&repo);
    assert_eq!(paths(&list), ["caf\u{fffd}", "caf\u{fffd}"]);
    assert!(list.files.iter().all(|f| f.kind == ChangeKind::Deleted));
}

#[test]
fn a_required_filter_next_to_git_is_found_without_it_in_path() {
    let repo = branch_repo();
    repo.write("data.dat", "one\n");
    repo.commit("add data");
    // A tool git needs but the inherited PATH (a Finder launch) lacks: it sits beside the git binary.
    let bin = repo.path().parent().expect("tmp").join("tools");
    fs::create_dir(&bin).expect("mkdir");
    script(&bin, "kyra-test-filter", "cat");
    let real = git();
    let wrapper = script(
        &bin,
        "git",
        &format!("exec '{}' \"$@\"", real.bin().display()),
    );
    repo.git(&["config", "filter.kyra.clean", "kyra-test-filter"]);
    repo.git(&["config", "filter.kyra.required", "true"]);
    repo.write(".gitattributes", "*.dat filter=kyra\n");
    repo.write("data.dat", "one\ntwo\n");
    let list = changes(&Git::new(wrapper, Duration::from_secs(10)), repo.path()).expect("changes");
    assert_eq!(file(&list, "data.dat").added, Some(2));
}

#[test]
fn an_untracked_symlink_counts_one_line_and_is_not_followed() {
    let repo = branch_repo();
    repo.write("target.txt", "1\n2\n3\n");
    std::os::unix::fs::symlink("target.txt", repo.path().join("link")).expect("symlink");
    std::os::unix::fs::symlink("/nonexistent/place", repo.path().join("dangling"))
        .expect("symlink");
    std::os::unix::fs::symlink("two\nlines", repo.path().join("odd")).expect("symlink");
    let list = changes_of(&repo);
    assert_eq!(file(&list, "link").added, Some(1));
    assert_eq!(file(&list, "odd").added, Some(2), "as the view shows it");
    assert_eq!(file(&list, "dangling").added, Some(1));
    assert_eq!(file(&list, "target.txt").added, Some(3));
}

#[test]
fn a_large_untracked_file_has_no_counts_and_text_counts_its_last_line() {
    let repo = branch_repo();
    let limit = kyra_desktop_lib::review::WHOLE_FILE_LIMIT as usize;
    repo.write("big.txt", "x\n".repeat(limit / 2 + 1));
    repo.write("just-over.txt", format!("{}y", "x\n".repeat(limit / 2)));
    repo.write("just-under.txt", "x\n".repeat(limit / 2));
    repo.write("no-newline.txt", "a\nb");
    repo.write("empty.txt", "");
    let list = changes_of(&repo);
    assert_eq!(file(&list, "big.txt").added, None);
    assert_eq!(file(&list, "just-over.txt").added, None);
    assert_eq!(file(&list, "just-under.txt").added, Some(limit as u32 / 2));
    assert_eq!(file(&list, "no-newline.txt").added, Some(2));
    assert_eq!(file(&list, "empty.txt").added, Some(0));
}

#[test]
fn a_nested_repo_is_not_listed_as_a_file() {
    let repo = branch_repo();
    let nested = repo.path().join("vendor/inner");
    fs::create_dir_all(&nested).expect("mkdir");
    git_in(&nested, &["init", "-q", "-b", "main"]);
    fs::write(nested.join("f.txt"), "f\n").expect("write");
    let list = changes_of(&repo);
    assert!(list.files.is_empty(), "{:?}", list.files);
}

#[test]
fn a_linked_worktree_is_read_on_its_own() {
    let repo = branch_repo();
    let wt = repo.worktree("t1");
    fs::write(wt.join("w.txt"), "w\n").expect("write");
    let list = changes(&git(), &wt).expect("changes");
    assert_eq!(paths(&list), ["w.txt"]);
    assert_eq!(list.base.label.as_deref(), Some("main"));
}

#[test]
fn a_folder_that_is_no_repo_is_an_error_without_output() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let error = changes(&git(), tmp.path()).expect_err("not a repo");
    assert!(error.to_string().contains("git rev-parse"), "{error}");
}

#[test]
fn git_is_found_without_homebrew_in_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let missing = tmp.path().join("homebrew-git");
    let plain = tmp.path().join("not-executable");
    fs::write(&plain, "#!/bin/sh\n").expect("write");
    let second = script(tmp.path(), "local-git", "exit 0");
    let third = script(tmp.path(), "other-git", "exit 0");
    let none = Path::new("/nonexistent");
    let locate = |list: &[&PathBuf]| {
        let list: Vec<PathBuf> = list.iter().map(|path| path.to_path_buf()).collect();
        Git::locate_among(&list, none, none)
    };
    let found = locate(&[&missing, &plain, &second, &third]).expect("found");
    assert_eq!(found.bin(), second);
    let error = locate(&[&missing, &plain]).expect_err("none");
    assert_eq!(error.to_string(), "git is not installed");
}

#[test]
fn the_systems_git_counts_only_when_the_developer_tools_are_there() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ran = tmp.path().join("ran");
    let system = script(tmp.path(), "git", &format!("touch '{}'", ran.display()));
    let tools = tmp.path().join("tools");
    let locate = |xcode_select: &str| {
        let xcode_select = script(tmp.path(), "xcode-select", xcode_select);
        Git::locate_among(std::slice::from_ref(&system), &system, &xcode_select)
    };
    let prints_tools = format!("[ \"$*\" = -p ] && echo '{}'", tools.display());
    for without in ["exit 2", &prints_tools] {
        let error = locate(without).expect_err("a placeholder");
        assert_eq!(error.to_string(), "git is not installed");
    }
    fs::create_dir_all(tools.join("usr/bin")).expect("mkdir");
    script(&tools.join("usr/bin"), "git", "exit 0");
    assert_eq!(locate(&prints_tools).expect("found").bin(), system);
    assert!(!ran.exists(), "running it opens the dialog");
}

#[test]
fn a_check_for_the_developer_tools_that_fails_is_not_told_as_a_missing_git() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ran = tmp.path().join("ran");
    let system = script(tmp.path(), "git", &format!("touch '{}'", ran.display()));
    let other = script(tmp.path(), "other-git", "exit 0");
    let killed = script(tmp.path(), "xcode-select", "kill -9 $$");
    for check in [Path::new("/nonexistent"), &killed] {
        let error = Git::locate_among(std::slice::from_ref(&system), &system, check);
        let text = error.expect_err("unknown").to_string();
        assert_eq!(text, "could not check if the developer tools are installed");
        // Another git is as good as ever.
        let both = [system.clone(), other.clone()];
        let found = Git::locate_among(&both, &system, check).expect("found");
        assert_eq!(found.bin(), other);
    }
    assert!(!ran.exists(), "running it opens the dialog");
}

/// Runs a fake git that starts a helper and then does `then`, with longer and longer timeouts until the helper did
/// start (the first run of a new script can be slow). Checks that the run timed out and the helper is dead.
fn assert_times_out_and_leaves_no_helper(then: &str) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let pidfile = tmp.path().join("pid");
    // The helper keeps the stdout pipe open.
    let body = format!("sleep 300 &\necho $! > '{}'\n{then}", pidfile.display());
    let bin = script(tmp.path(), "slow-git", &body);
    let mut limit = Duration::from_millis(100);
    let pid = loop {
        let started = Instant::now();
        let error = Git::new(bin.clone(), limit)
            .run(tmp.path(), &["status"])
            .expect_err("times out");
        let took = started.elapsed();
        assert!(took < limit + Duration::from_secs(30), "hung for {took:?}");
        assert!(error.to_string().contains("timed out"), "{error}");
        let written = fs::read_to_string(&pidfile).unwrap_or_default();
        if let Ok(pid) = written.trim().parse::<u32>() {
            break pid;
        }
        limit *= 2;
    };
    wait_for("the helper to die", || !alive(pid));
}

#[test]
fn a_run_past_its_timeout_fails_and_leaves_no_child() {
    assert_times_out_and_leaves_no_helper("wait");
}

#[test]
fn a_helper_that_outlives_git_and_holds_its_output_is_ended() {
    assert_times_out_and_leaves_no_helper("exit 0");
}

#[test]
fn a_helper_that_outlives_a_successful_run_is_ended() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = script(
        tmp.path(),
        "git",
        "sleep 300 >/dev/null 2>&1 </dev/null &\necho $!",
    );
    let out = Git::new(bin, Duration::from_secs(10))
        .run(tmp.path(), &["status"])
        .expect("run");
    let pid = String::from_utf8(out).expect("utf-8");
    let pid: u32 = pid.trim().parse().expect("number");
    wait_for("the helper to die", || !alive(pid));
}

#[test]
fn a_successful_run_neither_waits_for_stderr_nor_keeps_it_open() {
    let tmp = tempfile::tempdir().expect("tempdir");
    // With job control the helper gets a group of its own, so it outlives git. Writing to a pipe nobody reads ends it.
    let helper = "while :; do echo x; sleep 0.1; done >&2 </dev/null 2>/dev/null";
    let body = format!(
        "set -m\n({}) 3>&2 >/dev/null &\necho $!",
        helper.replace(">&2", ">&3")
    );
    let git = Git::new(script(tmp.path(), "git", &body), Duration::from_secs(10));
    let mut fastest = Duration::MAX;
    for _ in 0..5 {
        let started = Instant::now();
        let out = git.run(tmp.path(), &["status"]).expect("run");
        fastest = fastest.min(started.elapsed());
        let pid: u32 = String::from_utf8(out)
            .expect("utf-8")
            .trim()
            .parse()
            .expect("pid");
        wait_for("the helper to find its pipe closed", || !alive(pid));
    }
    assert!(fastest < Duration::from_millis(150), "{fastest:?}");
}

#[test]
fn an_output_past_the_limit_is_an_error_that_says_so() {
    let tmp = tempfile::tempdir().expect("tempdir");
    // It would never end on its own.
    let endless = script(tmp.path(), "endless", "echo $$ > pid; exec cat /dev/zero");
    let error = Git::new(endless, Duration::from_secs(30))
        .run(tmp.path(), &["diff"])
        .expect_err("too large");
    let text = error.to_string();
    assert!(
        text.contains("git diff") && text.contains("too large"),
        "{text}"
    );
    let pid = fs::read_to_string(tmp.path().join("pid")).expect("pid");
    let pid: u32 = pid.trim().parse().expect("number");
    wait_for("the endless git to die", || !alive(pid));
}

#[test]
fn a_caller_that_wants_the_beginning_gets_it_and_git_is_stopped() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let limit = Duration::from_secs(30);
    let endless = script(tmp.path(), "endless", "exec cat /dev/zero");
    let started = Instant::now();
    let head = Git::new(endless, limit)
        .run_head(tmp.path(), &["diff"], 1000)
        .expect("head");
    assert!(head.cut);
    assert_eq!(head.bytes, vec![0; 1000]);
    assert!(started.elapsed() < limit, "git was not stopped");
    // All of it fits, exactly.
    let short = script(tmp.path(), "short", "printf 12345");
    let head = Git::new(short, limit)
        .run_head(tmp.path(), &["diff"], 5)
        .expect("head");
    assert!(!head.cut);
    assert_eq!(head.bytes, b"12345");
}

#[test]
fn a_failure_tells_its_cause_in_plain_words_and_never_in_gits() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let failing = |said: &str| {
        let body = format!("echo \"{said}\" >&2; exit 128");
        let bin = script(tmp.path(), "failing", &body);
        let result = Git::new(bin, Duration::from_secs(10)).run(tmp.path(), &["diff"]);
        format!("{:#}", result.expect_err("fails"))
    };
    for (said, cause) in [
        (
            "fatal: not a git repository (or any of the parent directories): .git",
            "this folder is not in a git repository",
        ),
        (
            "fatal: detected dubious ownership in repository at '/SECRET'",
            "another user owns it",
        ),
        (
            "SECRET noise\nerror: cannot run SECRET\nfatal: a.psd: clean filter 'lfs' failed",
            "a required filter failed or is missing",
        ),
        ("fatal: index file corrupt", "the index is damaged"),
        (
            "fatal: Unable to create '/SECRET/.git/index.lock': File exists.",
            "the index is locked",
        ),
    ] {
        let text = failing(said);
        assert!(
            text.starts_with("git diff exited with code 128: "),
            "{text}"
        );
        assert!(text.contains(cause), "{said}: {text}");
        assert!(!text.contains("SECRET"), "{text}");
    }
    // The last thing said counts, however much a filter printed before it.
    let long = format!("{}\nfatal: index file corrupt", "noise\n".repeat(20_000));
    let log = tmp.path().join("log");
    fs::write(&log, long).expect("write");
    let bin = script(tmp.path(), "noisy", "cat log >&2; exit 128");
    let noisy = Git::new(bin, Duration::from_secs(10)).run(tmp.path(), &["diff"]);
    let text = noisy.expect_err("fails").to_string();
    assert!(text.contains("the index is damaged"), "{text}");
    // Anything else, and what only a filter said, stays unknown.
    for said in ["fatal: SECRET", "not a git repository"] {
        assert_eq!(failing(said), "git diff exited with code 128");
    }
}

#[test]
fn a_real_failure_is_told_by_its_cause() {
    let repo = branch_repo();
    repo.write(".git/index", "DIRC");
    let text = format!("{:#}", changes(&git(), repo.path()).expect_err("fails"));
    assert!(text.contains("the index is damaged"), "{text}");
}

fn counts(list: &Changes, path: &str) -> (Option<u32>, Option<u32>) {
    let found = file(list, path);
    (found.added, found.removed)
}

/// `path` is listed without counts, and opening it tells `cause`.
fn assert_uncounted(repo: &TestRepo, list: &Changes, path: &str, cause: &str) {
    let found = file(list, path);
    assert_eq!((found.added, found.removed), (None, None), "{path}");
    let (base, old) = (&list.base.commit, found.old_path.as_deref());
    let error = file_view(&git(), repo.path(), base, path, old).expect_err(path);
    let text = format!("{error:#}");
    assert!(text.contains(cause), "{path}: {text}");
}

/// Makes every `*.x` file go through a required filter whose program is missing.
fn break_filter(repo: &TestRepo) {
    repo.write(".git/info/attributes", "*.x filter=gone\n");
    repo.git(&["config", "filter.gone.clean", "kyra-no-such-tool"]);
    repo.git(&["config", "filter.gone.required", "true"]);
}

/// Beside whatever a test breaks: an edited rename, an edit not committed, a deletion, a touched file, and a binary
/// changed in a commit and touched since.
fn repo_with_good_changes(more: &[&str]) -> TestRepo {
    let repo = TestRepo::new();
    let long = |name: &str| {
        (1..=20)
            .map(|n| format!("{name} {n}\n"))
            .collect::<String>()
    };
    for name in ["old", "edited", "deleted", "touched"].iter().chain(more) {
        repo.write(name, long(name));
    }
    repo.write("image", "\0old");
    repo.write("lost-same", "\0same");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.git(&["mv", "old", "new"]);
    repo.write("new", long("old") + "more\n");
    repo.write("image", "\0new");
    repo.commit("rename");
    repo.write("edited", long("edited") + "more\n");
    repo.git(&["rm", "-q", "deleted"]);
    touch_without_changing(&repo, "touched");
    touch_without_changing(&repo, "image");
    repo
}

fn assert_good_changes(list: &Changes) {
    let new = file(list, "new");
    assert_eq!((new.kind, new.uncommitted), (ChangeKind::Renamed, false));
    assert_eq!(new.old_path.as_deref(), Some("old"));
    assert_eq!(counts(list, "new"), (Some(1), Some(0)));
    let edited = file(list, "edited");
    assert_eq!(
        (edited.kind, edited.uncommitted),
        (ChangeKind::Modified, true)
    );
    assert_eq!(counts(list, "edited"), (Some(1), Some(0)));
    assert_eq!(file(list, "deleted").kind, ChangeKind::Deleted);
    assert_eq!(counts(list, "deleted"), (Some(0), Some(20)));
    assert!(!paths(list).contains(&"touched"), "{list:?}");
    assert_eq!(counts(list, "image"), (None, None));
    assert!(!file(list, "image").uncommitted);
}

const FILTER: &str = "a required filter failed or is missing";

#[test]
fn a_failing_filter_costs_only_its_own_files_their_counts() {
    let repo = repo_with_good_changes(&["tracked.x", "committed.x", "lost.x", "lost.txt"]);
    repo.write("committed.x", "c\n");
    let committed = fs::File::open(repo.path().join("committed.x")).expect("open");
    let older = std::time::SystemTime::now() - Duration::from_secs(60);
    committed.set_modified(older).expect("touch");
    repo.git(&["commit", "-q", "-m", "c", "committed.x"]);
    for name in ["lost.x", "lost.txt"] {
        repo.git(&["rm", "-q", "--cached", name]);
        repo.write(name, "l\n");
    }
    repo.git(&["rm", "-q", "--cached", "lost-same"]);
    let before = fs::read(repo.path().join("tracked.x")).expect("read");
    break_filter(&repo);
    // Of another size, and of the same one in the second the index was written: git then runs the filter just to
    // name what changed.
    let same_size = vec![b'z'; before.len()];
    for content in [b"t\n".to_vec(), same_size] {
        touch_without_changing(&repo, "image");
        let off = [
            "-c",
            "filter.gone.clean=",
            "-c",
            "filter.gone.required=false",
        ];
        repo.git(&[&off[..], &["update-index", "--force-write-index"]].concat());
        repo.write("tracked.x", content);
        let list = changes_of(&repo);
        assert_good_changes(&list);
        for name in ["tracked.x", "lost.x"] {
            let found = file(&list, name);
            assert_eq!(
                (found.kind, found.uncommitted),
                (ChangeKind::Modified, true)
            );
            assert_uncounted(&repo, &list, name, FILTER);
        }
        // Its new content is in the index, so git has nothing to filter.
        assert_eq!(counts(&list, "committed.x"), (Some(1), Some(20)));
        assert!(!file(&list, "committed.x").uncommitted);
        assert_eq!(counts(&list, "lost.txt"), (Some(1), Some(20)));
        assert!(!paths(&list).contains(&"lost-same"));
    }
}

#[test]
fn a_tracked_file_that_cannot_be_read_costs_only_itself_its_counts() {
    let repo = repo_with_good_changes(&["closed"]);
    repo.write("closed", "c\n");
    repo.write("closed-new", "n\n");
    repo.git(&["add", "closed-new"]);
    repo.write("closed-new", "n2\n");
    for name in ["closed", "closed-new"] {
        let path = repo.path().join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).expect("chmod");
        if fs::File::open(&path).is_ok() {
            return; // Root reads everything.
        }
    }
    let list = changes_of(&repo);
    assert_good_changes(&list);
    assert_eq!(file(&list, "closed").kind, ChangeKind::Modified);
    assert_eq!(file(&list, "closed-new").kind, ChangeKind::Added);
    for name in ["closed", "closed-new"] {
        assert!(file(&list, name).uncommitted);
        assert_uncounted(&repo, &list, name, "could not");
    }
}

/// A git that writes a line in `<dir>/runs` each time it is started.
fn counting_git(dir: &Path) -> (Git, PathBuf) {
    let runs = dir.join("runs");
    (
        git_after(dir, &format!("echo >> '{}'", runs.display())),
        runs,
    )
}

#[test]
fn the_runs_of_git_do_not_grow_with_the_files_it_cannot_compare() {
    let names: Vec<String> = (0..300).map(|n| format!("{n:03}.x")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let repo = repo_with_good_changes(&names);
    for name in &names {
        repo.write(name, "x\n");
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let (counting, log) = counting_git(tmp.path());
    let runs = || {
        let _ = fs::remove_file(&log);
        let list = changes(&counting, repo.path()).expect("changes");
        (list, fs::read_to_string(&log).expect("read").len())
    };
    let (list, normal) = runs();
    assert_eq!(counts(&list, "000.x"), (Some(1), Some(20)));
    // Nothing more than one diff, one status, one list of untracked files, and what finds the base.
    assert!(normal <= 11, "{normal}");
    break_filter(&repo);
    let (list, broken) = runs();
    assert!(broken <= 100, "{broken}");
    assert_good_changes(&list);
    for name in names {
        assert_eq!(counts(&list, name), (None, None), "{name}");
    }
}

/// Gives `path` another time than the one the index recorded, and nothing else.
fn age(repo: &TestRepo, path: &str) {
    let file = fs::File::open(repo.path().join(path)).expect("open");
    let older = std::time::SystemTime::now() - Duration::from_secs(3600);
    file.set_modified(older).expect("touch");
}

#[test]
fn a_binary_that_was_only_touched_is_not_a_change() {
    let repo = TestRepo::new();
    repo.write(".git/info/attributes", "*.y filter=fine\n");
    repo.git(&["config", "filter.fine.clean", "tr q Q"]);
    repo.git(&["config", "filter.fine.required", "true"]);
    let touched = ["touched", "touched.y", "lost", "odd\n\"name"];
    let changed = [
        "changed",
        "changed.y",
        "staged",
        "committed",
        "mode",
        "lost-changed",
    ];
    for name in touched.iter().chain(&changed) {
        repo.write(name, "\0q old");
    }
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("committed", "\0q new");
    repo.commit("change");
    for name in ["changed", "changed.y", "staged", "lost-changed"] {
        repo.write(name, "\0q new");
    }
    repo.git(&["add", "staged"]);
    repo.git(&["rm", "-q", "--cached", "-f", "lost", "lost-changed"]);
    let mode = fs::Permissions::from_mode(0o755);
    fs::set_permissions(repo.path().join("mode"), mode).expect("chmod");
    let tmp = tempfile::tempdir().expect("tempdir");
    let (counting, log) = counting_git(tmp.path());
    let runs = || {
        let _ = fs::remove_file(&log);
        let list = changes(&counting, repo.path()).expect("changes");
        (list, fs::read_to_string(&log).expect("read").len())
    };
    for name in touched.iter().chain(&changed) {
        age(&repo, name);
    }
    let (list, with_binaries) = runs();
    let mut expected = changed.to_vec();
    expected.sort();
    assert_eq!(paths(&list), expected);
    for name in changed {
        assert_eq!(counts(&list, name), (None, None), "{name}");
        assert_eq!(file(&list, name).kind, ChangeKind::Modified);
        assert_eq!(file(&list, name).uncommitted, name != "committed", "{name}");
    }
    // One more run, and only while there are such files. Files the index lost have theirs, besides their own diff.
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "all"]);
    let (list, without) = runs();
    assert_eq!(paths(&list), expected);
    assert_eq!(with_binaries, without + 3);
}

/// On a branch that committed a change to `image`, seen as binary, which was touched since.
fn assert_touched_stays_listed(repo: &TestRepo) {
    age(repo, "image");
    let list = changes_of(repo);
    assert_eq!(paths(&list), ["image"]);
    assert_eq!(counts(&list, "image"), (None, None));
}

#[test]
fn a_binary_whose_mode_only_the_index_knows_is_still_a_change_once_touched() {
    let repo = TestRepo::new();
    repo.write("image", "\0old");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.git(&["config", "core.fileMode", "false"]);
    repo.git(&["update-index", "--chmod=+x", "image"]);
    assert_touched_stays_listed(&repo);
    repo.git(&["commit", "-q", "-m", "mode"]);
    assert_touched_stays_listed(&repo);
    // Also when git status fails, for a file of the same size whose filter does.
    repo.write("bad.x", "one\n");
    repo.git(&["add", "bad.x"]);
    repo.git(&["commit", "-q", "-m", "bad"]);
    repo.write("same", "\0same");
    break_filter(&repo);
    age(&repo, "image");
    // The index and the file in the same second: git then looks at the content.
    let off = [
        "-c",
        "filter.gone.clean=",
        "-c",
        "filter.gone.required=false",
    ];
    repo.git(&[&off[..], &["update-index", "--add", "same"]].concat());
    repo.write("bad.x", "two\n");
    let status = command(repo.path())
        .args(["status", "--no-renames"])
        .output();
    assert!(!status.expect("status").status.success());
    let list = changes_of(&repo);
    assert_eq!(paths(&list), ["bad.x", "image", "same"]);
    assert!(!file(&list, "image").uncommitted);
}

#[test]
fn a_file_whose_line_ends_only_the_index_knows_is_still_a_change_once_touched() {
    let repo = TestRepo::new();
    repo.write(".git/info/attributes", "image -diff\n");
    repo.write("image", "a\nb\n");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("image", "a\r\nb\r\n");
    repo.commit("line ends");
    repo.git(&["config", "core.autocrlf", "input"]);
    assert_touched_stays_listed(&repo);
}

#[test]
fn a_binary_in_conflict_stays_listed_whatever_is_on_disk() {
    let repo = TestRepo::new();
    repo.write("image", "\0old");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("image", "\0ours");
    repo.commit("ours");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("image", "\0theirs");
    repo.commit("theirs");
    repo.git(&["checkout", "-q", "feature"]);
    let merge = command(repo.path()).args(["merge", "-q", "main"]).output();
    assert!(!merge.expect("merge").status.success(), "a conflict");
    // The base is now what main has: put that, and what both had, on disk.
    for content in ["\0theirs", "\0old"] {
        repo.write("image", content);
        age(&repo, "image");
        let list = changes_of(&repo);
        assert!(paths(&list).contains(&"image"), "{content:?}");
        assert!(file(&list, "image").uncommitted);
    }
}

#[test]
fn a_binary_rewritten_after_git_status_looked_is_still_a_change() {
    let repo = TestRepo::new();
    repo.write("image", "\0old");
    repo.commit("base");
    age(&repo, "image");
    let tmp = tempfile::tempdir().expect("tempdir");
    let image = repo.path().join("image");
    let body = format!(
        "case \"$*\" in *--numstat*) printf 'new' > '{0}'; printf '\\0new' > '{0}';; esac",
        image.display()
    );
    let list = changes(&git_after(tmp.path(), &body), repo.path()).expect("changes");
    assert_eq!(paths(&list), ["image"]);
}

#[test]
fn a_binary_too_slow_to_compare_stays_in_the_list() {
    let repo = TestRepo::new();
    repo.write("image", "\0old");
    repo.commit("base");
    repo.git(&["rm", "-q", "--cached", "image"]);
    assert!(changes_of(&repo).files.is_empty());
    let tmp = tempfile::tempdir().expect("tempdir");
    let body = "case \"$*\" in *'ls-files -m'*) exec sleep 300;; esac";
    let bin = git_after(tmp.path(), body).bin().to_path_buf();
    let list = changes(&Git::new(bin, Duration::from_secs(2)), repo.path()).expect("changes");
    assert_eq!(paths(&list), ["image"]);
}

#[test]
fn a_filter_that_works_is_not_held_back_by_one_that_fails() {
    let mut names: Vec<String> = (0..60).map(|n| format!("{n:02}.y")).collect();
    names.extend((0..12).map(|n| format!("{:02}.x", n * 5)));
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let repo = repo_with_good_changes(&names);
    break_filter(&repo);
    repo.write(".git/info/attributes", "*.x filter=gone\n*.y filter=fine\n");
    repo.git(&["config", "filter.fine.clean", "cat"]);
    for name in &names {
        match name.ends_with(".x") {
            true => repo.write(name, "x\n"),
            false => age(&repo, name),
        }
    }
    let list = changes_of(&repo);
    assert_good_changes(&list);
    let filtered = list.files.iter().filter(|f| f.path.contains('.'));
    let listed: Vec<&str> = filtered.map(|f| f.path.as_str()).collect();
    let mut broken: Vec<&str> = names
        .iter()
        .copied()
        .filter(|n| n.ends_with(".x"))
        .collect();
    broken.sort();
    assert_eq!(listed, broken);
}

#[test]
fn the_time_spent_on_files_git_cannot_compare_is_limited() {
    let names: Vec<String> = (0..40).map(|n| format!("{n:02}.x")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let repo = repo_with_good_changes(&names);
    for name in &names {
        repo.write(name, "x\n");
    }
    break_filter(&repo);
    repo.git(&["config", "filter.gone.clean", "sleep 0.4; exit 1"]);
    let bin = git().bin().to_path_buf();
    let started = Instant::now();
    // Half of a run's limit is spent on them.
    let list = changes(&Git::new(bin, Duration::from_secs(3)), repo.path()).expect("changes");
    let took = started.elapsed();
    assert!(took < Duration::from_secs(8), "{took:?}");
    assert_good_changes(&list);
    for name in names {
        assert_eq!(counts(&list, name), (None, None), "{name}");
    }
}

#[test]
fn a_git_that_dies_is_run_once_more_and_one_that_was_stopped_is_not() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let log = tmp.path().join("runs");
    let run = |then: &str, limit: usize| {
        let _ = fs::remove_file(&log);
        let body = format!(
            "echo >> '{0}'\nruns=$(wc -l < '{0}')\n{then}",
            log.display()
        );
        let git = Git::new(script(tmp.path(), "git", &body), Duration::from_secs(2));
        let out = git.run_head(tmp.path(), &["diff"], limit);
        let runs = fs::read_to_string(&log).expect("read").len();
        (out.map(|head| head.bytes).map_err(|e| e.to_string()), runs)
    };
    let once = "echo part; [ $runs -eq 1 ] && kill -9 $$; echo whole";
    assert_eq!(run(once, 100), (Ok(b"part\nwhole\n".to_vec()), 2));
    let dead = Err("git diff was killed by a signal".to_owned());
    assert_eq!(run("kill -9 $$", 100), (dead, 2));
    assert_eq!(run("exec cat /dev/zero", 1), (Ok(vec![0]), 1));
    let (stopped, runs) = run("exec sleep 300", 100);
    assert!(stopped.expect_err("stopped").contains("timed out"));
    assert_eq!(runs, 1);
}

#[test]
fn a_timeout_while_counting_still_fails_the_list() {
    let repo = repo_with_good_changes(&["tracked.x"]);
    repo.write("tracked.x", "t\n");
    break_filter(&repo);
    let tmp = tempfile::tempdir().expect("tempdir");
    // The whole diff fails, and the one of a few files never ends.
    let body = "case \"$*\" in *--numstat*tracked.x*) exec sleep 300;; esac";
    let bin = git_after(tmp.path(), body).bin().to_path_buf();
    let slow = Git::new(bin, Duration::from_secs(2));
    let error = changes(&slow, repo.path()).expect_err("times out");
    assert!(error.to_string().contains("timed out"), "{error}");
}

#[test]
fn a_clone_without_all_its_history_is_never_completed() {
    let origin = repo_with_good_changes(&["b.ts", "moved"]);
    origin.write("b.ts", "two\n");
    origin.git(&["mv", "moved", "moved-too"]);
    origin.write("added", "a\n");
    origin.commit("change");
    origin.git(&["config", "uploadpack.allowFilter", "true"]);
    origin.git(&["checkout", "-q", "main"]);
    let tmp = tempfile::tempdir().expect("tempdir");
    let url = format!("file://{}", origin.path().display());
    let filter = "--filter=blob:none";
    git_in(
        tmp.path(),
        &["clone", "-q", filter, "-b", "feature", &url, "clone"],
    );
    let root = tmp.path().join("clone");
    let objects = || tree(&root.join(".git/objects"));
    let before = objects();
    // Whatever git this Mac has: each has to obey.
    let only = |bin: &str| {
        let system = Path::new("/usr/bin/git");
        Git::locate_among(&[bin.into()], system, Path::new("/usr/bin/xcode-select"))
    };
    let others = ["/opt/homebrew/bin/git", "/usr/bin/git"].map(only);
    // Git 2.39, the one of Xcode 16, fails as a whole where a newer one answers "missing".
    let body = format!(
        "case \"$*\" in *'cat-file --batch-check'*) echo 'fatal: could not fetch x from promisor remote' >&2; exit 128;; esac\nexec '{}' \"$@\"",
        git().bin().display()
    );
    let old = Git::new(script(tmp.path(), "old", &body), Duration::from_secs(10));
    let gits = [git(), old].into_iter().chain(others.into_iter().flatten());
    for git in gits {
        let bin = git.bin().display();
        let list = changes(&git, &root).unwrap_or_else(|error| panic!("{bin}: {error:#}"));
        // An edited rename cannot be told without the old content: it is a file less and a file more.
        let listed: Vec<_> = list.files.iter().map(|f| (&f.path[..], f.kind)).collect();
        let expected = [
            ("added", ChangeKind::Added),
            ("b.ts", ChangeKind::Modified),
            ("deleted", ChangeKind::Deleted),
            ("edited", ChangeKind::Modified),
            ("image", ChangeKind::Modified),
            ("moved-too", ChangeKind::Renamed),
            ("new", ChangeKind::Added),
            ("old", ChangeKind::Deleted),
        ];
        assert_eq!(listed, expected, "{bin}");
        for found in &list.files {
            let (base, old) = (&list.base.commit, found.old_path.as_deref());
            let view = file_view(&git, &root, base, &found.path, old);
            let known = match &found.path[..] {
                "added" => Some((1, 0)),
                "new" => Some((21, 0)),
                "moved-too" => Some((0, 0)),
                _ => None,
            };
            assert_eq!(
                counts(&list, &found.path),
                (known.map(|k| k.0), known.map(|k| k.1))
            );
            assert!(!found.uncommitted);
            let Err(error) = view else {
                assert!(known.is_some(), "{bin}: {}", found.path);
                continue;
            };
            let text = format!("{error:#}");
            let cause = "part of the history is not on this computer";
            assert!(known.is_none() && text.contains(cause), "{bin}: {text}");
            assert!(!text.contains("promisor"), "{bin}: {text}");
        }
        assert!(objects() == before, "{bin} fetched");
    }
}

/// A fake git that prints its arguments, one per line.
fn print_args(dir: &Path) -> Git {
    let bin = script(dir, "print-args", "printf '%s\\n' \"$@\"");
    Git::new(bin, Duration::from_secs(10))
}

#[test]
fn no_diff_runs_without_the_flags_that_keep_external_programs_out() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let fake = print_args(tmp.path());
    for args in [
        &["diff", "HEAD"][..],
        &["-c", "a.b=c", "diff", "HEAD"],
        &["-c", "a.b=c", "-c", "d.e=f", "diff-index", "HEAD"],
        &["show", "HEAD"],
        &["log", "-p"],
    ] {
        let out = fake.run(tmp.path(), args).expect("run");
        let out = String::from_utf8(out).expect("utf-8");
        let printed: Vec<&str> = out.lines().collect();
        let sub = args.len() - 2;
        let end = [args[sub], "--no-ext-diff", "--no-textconv", args[sub + 1]];
        assert!(printed.ends_with(&end), "{args:?}: {printed:?}");
    }
    let out = fake.run(tmp.path(), &["status"]).expect("run");
    assert!(out.ends_with(b"\nstatus\n"), "{out:?}");
    // With the programs configured for real, and no flags from the caller.
    let repo = branch_repo();
    repo.write(".gitattributes", "*.ts diff=ts\n");
    repo.git(&["config", "diff.external", "/usr/bin/false"]);
    repo.git(&["config", "diff.ts.textconv", "/usr/bin/false"]);
    repo.write("b.ts", "two\n");
    let out = git().run(repo.path(), &["diff", "HEAD"]).expect("diff");
    assert!(String::from_utf8_lossy(&out).contains("+two"), "{out:?}");
}

#[test]
fn a_large_output_and_a_large_stdin_do_not_deadlock() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let big_out = script(tmp.path(), "out", "head -c 5000000 /dev/zero");
    let out = Git::new(big_out, Duration::from_secs(10))
        .run(tmp.path(), &["cat-file"])
        .expect("run");
    assert_eq!(out.len(), 5_000_000);
    // Fills the pipe while the child never reads: a write that blocks would hang until the timeout.
    let deaf = script(tmp.path(), "deaf", "sleep 0.2; echo done");
    let started = Instant::now();
    let out = Git::new(deaf, Duration::from_secs(10))
        .run_with(tmp.path(), &["hash-object"], &vec![7u8; 5_000_000], &[0])
        .expect("run_with");
    assert_eq!(out, b"done\n");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn stdin_reaches_the_child_and_listed_exit_codes_are_success() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cat = Git::new(
        script(tmp.path(), "echo-stdin", "cat; exit 1"),
        Duration::from_secs(10),
    );
    assert_eq!(
        cat.run_with(tmp.path(), &["x"], b"hello", &[0, 1])
            .expect("ok"),
        b"hello"
    );
    assert!(cat.run_with(tmp.path(), &["x"], b"hello", &[0]).is_err());
}

#[test]
fn an_error_names_the_subcommand_and_code_but_never_the_output() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = script(
        tmp.path(),
        "angry",
        "echo SECRET-STDOUT; echo SECRET-STDERR >&2; exit 3",
    );
    let error = Git::new(bin, Duration::from_secs(10))
        .run(tmp.path(), &["show", "secret.txt"])
        .expect_err("fails");
    let text = format!("{error:#}");
    assert!(text.contains("git show") && text.contains('3'), "{text}");
    assert!(!text.contains("SECRET"), "{text}");
}

/// Gives an environment variable back its previous value when the test ends, pass or fail.
struct EnvVar(&'static str, Option<OsString>);
impl EnvVar {
    fn set(name: &'static str, value: impl AsRef<OsStr>) -> EnvVar {
        let previous = std::env::var_os(name);
        std::env::set_var(name, value);
        EnvVar(name, previous)
    }
}
impl Drop for EnvVar {
    fn drop(&mut self) {
        match self.1.take() {
            Some(previous) => std::env::set_var(self.0, previous),
            None => std::env::remove_var(self.0),
        }
    }
}

#[test]
fn a_test_variable_gets_its_previous_value_back() {
    let name = "KYRA_TEST_VARIABLE";
    let _outer = EnvVar::set(name, "before");
    drop(EnvVar::set(name, "during"));
    assert_eq!(std::env::var(name).as_deref(), Ok("before"));
}

#[test]
fn tool_folders_outside_homebrew_are_in_the_path_when_they_exist() {
    let home = tempfile::tempdir().expect("tempdir");
    for dir in [".asdf/shims", ".local/share/mise/shims"] {
        fs::create_dir_all(home.path().join(dir)).expect("mkdir");
    }
    let fake = Git::new(
        script(home.path(), "print-path", "echo \"$PATH\""),
        Duration::from_secs(10),
    );
    let _home = EnvVar::set("HOME", home.path());
    let out = fake.run(home.path(), &["x"]).expect("run");
    let out = String::from_utf8(out).expect("utf-8");
    let dirs: Vec<PathBuf> = std::env::split_paths(out.trim()).collect();
    let at = |dir: &Path| dirs.iter().position(|d| d == dir);
    let (asdf, mise) = (".asdf/shims", ".local/share/mise/shims");
    let found = at(&home.path().join(asdf)).expect("asdf");
    assert!(at(&home.path().join(mise)).is_some(), "{dirs:?}");
    assert!(at(&home.path().join(".nix-profile/bin")).is_none());
    // A shim fails when no version is chosen: it must not hide a program that was already found.
    let inherited = std::env::var_os("PATH").expect("PATH");
    let last = std::env::split_paths(&inherited).filter_map(|dir| at(&dir));
    assert!(last.max().expect("inherited") < found, "{dirs:?}");
    if let Some(homebrew) = at(Path::new("/opt/homebrew/bin")) {
        assert!(homebrew < at(Path::new("/usr/bin")).expect("inherited"));
    }
}

#[test]
fn inherited_git_variables_do_not_redirect_the_read() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let other = TestRepo::new();
    other.write("elsewhere.txt", "e\n");
    other.commit("elsewhere");
    let repo = branch_repo();
    repo.write("here.txt", "h\n");
    let env_dump = Git::new(
        script(tmp.path(), "env-dump", "env"),
        Duration::from_secs(10),
    );
    let _dir = EnvVar::set("GIT_DIR", other.path().join(".git"));
    let _tree = EnvVar::set("GIT_WORK_TREE", other.path());
    let _index = EnvVar::set("GIT_INDEX_FILE", other.path().join(".git/index"));
    let _parameters = EnvVar::set("GIT_CONFIG_PARAMETERS", "'core.bare'='true'");
    let _shallow = EnvVar::set("GIT_SHALLOW_FILE", other.path().join("b.ts"));
    let _graft = EnvVar::set("GIT_GRAFT_FILE", other.path().join("b.ts"));
    // The count goes last and is dropped first: without its pairs every git in this process would fail.
    let _key = EnvVar::set("GIT_CONFIG_KEY_0", "core.bare");
    let _value = EnvVar::set("GIT_CONFIG_VALUE_0", "true");
    let _count = EnvVar::set("GIT_CONFIG_COUNT", "1");
    let dumped = String::from_utf8(env_dump.run(tmp.path(), &["x"]).expect("env")).expect("utf-8");
    for name in [
        "GIT_DIR=",
        "GIT_WORK_TREE=",
        "GIT_INDEX_FILE=",
        "GIT_CONFIG_PARAMETERS=",
        "GIT_CONFIG_COUNT=",
        "GIT_CONFIG_KEY_",
        "GIT_CONFIG_VALUE_",
        "GIT_SHALLOW_FILE=",
        "GIT_GRAFT_FILE=",
    ] {
        assert!(!dumped.contains(name), "{name} leaked: {dumped}");
    }
    for fixed in ["GIT_OPTIONAL_LOCKS=0", "GIT_TERMINAL_PROMPT=0", "LC_ALL=C"] {
        assert!(
            dumped.lines().any(|l| l == fixed),
            "{fixed} missing: {dumped}"
        );
    }
    let list = changes(&git(), repo.path()).expect("changes");
    assert_eq!(paths(&list), ["here.txt"]);
}
