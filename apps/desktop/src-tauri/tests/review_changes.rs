//! The git runner and the list of a branch's changes, against real repositories and fake `git` binaries.

use kyra_desktop_lib::review::changes::{base, changes};
use kyra_desktop_lib::review::{Base, ChangeKind, ChangedFile, Changes, Git};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod common;
use common::repo::{git_in, TestRepo};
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

/// `main` with `a.ts`/`b.ts` committed, then a branch `feature` checked out.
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
            commit: "HEAD".to_owned(),
            label: None
        }
    );
    assert_eq!(paths(&list), ["a.ts"]);
    assert!(file(&list, "a.ts").uncommitted);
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
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    for name in ["swap.md", "swap.ts"] {
        repo.write(name, &after);
    }
    repo.write(".gitattributes", "*.ts diff=ts\n");
    repo.write("a.ts", "x\n");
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
        ("diff.algorithm", "patience"),
        ("diff.ts.algorithm", "patience"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.mnemonicPrefix", "true"),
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
        [".gitattributes", "a.ts", "b.ts", "swap.md", "swap.ts"]
    );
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
    repo.write("other.txt", "O\n");
    let list = changes_of(&repo);
    assert_eq!(paths(&list), ["locked.txt", "other.txt"]);
    let entry = file(&list, "locked.txt");
    assert_eq!(entry.kind, ChangeKind::Modified);
    assert_eq!((entry.added, entry.removed), (None, None));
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
    let list = changes_of(&repo);
    assert_eq!(file(&list, "link").added, Some(1));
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
    assert!(
        list.files.iter().all(|f| !f.path.ends_with('/')),
        "{:?}",
        list.files
    );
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
    let second = script(tmp.path(), "local-git", "exit 0");
    let third = script(tmp.path(), "system-git", "exit 0");
    let found =
        Git::locate_among(&[missing.clone(), second.clone(), third.clone()]).expect("found");
    assert_eq!(found.bin(), second);
    assert!(Git::locate_among(&[missing]).is_err());
}

#[test]
fn a_run_past_its_timeout_fails_and_leaves_no_child() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let pidfile = tmp.path().join("pid");
    // The grandchild keeps the stdout pipe open, like a helper git spawned.
    let bin = script(
        tmp.path(),
        "slow-git",
        &format!("sleep 30 &\necho $! > '{}'\nwait", pidfile.display()),
    );
    let slow = Git::new(bin, Duration::from_millis(200));
    let started = Instant::now();
    let error = slow.run(tmp.path(), &["status"]).expect_err("times out");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "hung for {:?}",
        started.elapsed()
    );
    assert!(error.to_string().contains("timed out"), "{error}");
    let pid: u32 = fs::read_to_string(&pidfile)
        .expect("pid")
        .trim()
        .parse()
        .expect("number");
    wait_for("the grandchild to die", || !alive(pid));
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

/// Restores an environment variable when the test ends, pass or fail.
struct EnvVar(&'static str);
impl EnvVar {
    fn set(name: &'static str, value: &Path) -> EnvVar {
        std::env::set_var(name, value);
        EnvVar(name)
    }
}
impl Drop for EnvVar {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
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
    let _dir = EnvVar::set("GIT_DIR", &other.path().join(".git"));
    let _tree = EnvVar::set("GIT_WORK_TREE", other.path());
    let _index = EnvVar::set("GIT_INDEX_FILE", &other.path().join(".git/index"));
    let dumped = String::from_utf8(env_dump.run(tmp.path(), &["x"]).expect("env")).expect("utf-8");
    for name in ["GIT_DIR=", "GIT_WORK_TREE=", "GIT_INDEX_FILE="] {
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
