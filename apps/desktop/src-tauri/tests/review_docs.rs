//! The documents of a lane, read from the disk of both checkouts, against real repositories.

use kyra_desktop_lib::commands::review::ReviewState;
use kyra_desktop_lib::review::changes::changes;
use kyra_desktop_lib::review::docs::{
    doc_view, docs, sol_numbers, Against, DocEntry, DocSource, DocView,
};
use kyra_desktop_lib::review::reviewed::Shown;
use kyra_desktop_lib::review::Git;
use kyra_gitdir::repo_at;
use std::fs::{self, File};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::time::{Duration, SystemTime};

mod common;
use common::repo::{git_in, TestRepo};

fn git() -> Git {
    Git::locate().expect("git is installed")
}

/// `main` with `odd/` ignored, as the author keeps it, and one versioned document.
fn project() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(".gitignore", "odd/\n");
    repo.write("docs/guide.md", "# Guide\n");
    repo.commit("base");
    repo
}

/// A repo that versions `odd/`, as Kyra does.
fn versioned_project() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("odd/guide.md", "# Guide\n");
    repo.commit("base");
    repo
}

fn listing(checkout: &Path) -> Vec<DocEntry> {
    let repo = repo_at(checkout).expect("a checkout");
    let list = changes(&git(), &repo.current.root).expect("changes");
    docs(&git(), &repo, &list).expect("docs")
}

fn entry<'a>(list: &'a [DocEntry], path: &str) -> &'a DocEntry {
    list.iter()
        .find(|e| e.path == path)
        .unwrap_or_else(|| panic!("{path} is not listed: {:?}", paths(list)))
}

fn paths(list: &[DocEntry]) -> Vec<&str> {
    list.iter().map(|e| e.path.as_str()).collect()
}

fn view(
    checkout: &Path,
    path: &str,
    old_path: Option<&str>,
    source: DocSource,
    opened: Option<&str>,
) -> anyhow::Result<DocView> {
    let repo = repo_at(checkout).expect("a checkout");
    let base = changes(&git(), &repo.current.root)
        .expect("changes")
        .base
        .commit;
    doc_view(&git(), &repo, &base, path, old_path, source, opened)
}

fn age(path: &Path, seconds_ago: u64) {
    let when = SystemTime::now() - Duration::from_secs(seconds_ago);
    File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(when)
        .expect("set mtime");
}

fn write_aged(root: &Path, rel: &str, text: &str, seconds_ago: u64) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, text).expect("write");
    age(&path, seconds_ago);
}

#[test]
fn ignored_documents_are_found_in_both_checkouts() {
    let repo = project();
    let wt = repo.worktree("feature");
    repo.write("odd/tasks/from-main.md", "main\n");
    fs::create_dir_all(wt.join("odd/tasks")).unwrap();
    fs::write(wt.join("odd/tasks/from-worktree.md"), "worktree\n").unwrap();
    let list = listing(&wt);
    assert_eq!(
        entry(&list, "odd/tasks/from-main.md").source,
        DocSource::Main
    );
    assert_eq!(
        entry(&list, "odd/tasks/from-worktree.md").source,
        DocSource::Worktree
    );
}

#[test]
fn what_only_main_versions_is_not_a_document_of_the_worktree() {
    let repo = project();
    let wt = repo.worktree("feature");
    repo.write("docs/later.md", "another task\n");
    repo.write("docs/mine.md", "theirs\n");
    repo.commit("main moves on");
    write_aged(&wt, "docs/mine.md", "mine\n", 500);
    let list = listing(&wt);
    // The guide is the project's documentation, listed after the lane's own.
    assert_eq!(paths(&list), ["docs/mine.md", "docs/guide.md"]);
    assert_eq!(entry(&list, "docs/mine.md").source, DocSource::Worktree);
}

#[test]
fn the_documents_of_a_repo_inside_this_one_are_left_out() {
    let repo = project();
    repo.write("docs/nested/inner.md", "inner\n");
    let nested = repo.path().join("docs/nested");
    git_in(&nested, &["init", "-q"]);
    git_in(&nested, &["add", "-A"]);
    let who = [
        "-c",
        "user.name=Kyra Test",
        "-c",
        "user.email=kyra@example.invalid",
    ];
    git_in(
        &nested,
        &[&who[..], &["commit", "-q", "-m", "inner"]].concat(),
    );
    repo.commit("add the nested repo");
    let wt = repo.worktree("feature");
    write_aged(&wt, "docs/nested/inner.md", "inner\n", 100);
    fs::write(wt.join("docs/nested/.git"), "gitdir: elsewhere\n").unwrap();
    repo.write("docs/own.md", "own\n");
    assert_eq!(paths(&listing(&wt)), ["docs/own.md", "docs/guide.md"]);
    assert_eq!(
        paths(&listing(repo.path())),
        ["docs/own.md", "docs/guide.md"]
    );
}

#[test]
fn two_equal_copies_are_one_entry_and_different_ones_show_the_newest() {
    let repo = project();
    let wt = repo.worktree("feature");
    write_aged(repo.path(), "odd/same.md", "same\n", 500);
    write_aged(&wt, "odd/same.md", "same\n", 100);
    write_aged(repo.path(), "odd/newer-here.md", "old\n", 500);
    write_aged(&wt, "odd/newer-here.md", "new\n", 100);
    write_aged(repo.path(), "odd/newer-there.md", "new\n", 100);
    write_aged(&wt, "odd/newer-there.md", "old\n", 500);
    let list = listing(&wt);
    assert_eq!(list.iter().filter(|e| e.path == "odd/same.md").count(), 1);
    assert_eq!(entry(&list, "odd/same.md").source, DocSource::Main);
    assert_eq!(
        entry(&list, "odd/newer-here.md").source,
        DocSource::Worktree
    );
    assert_eq!(entry(&list, "odd/newer-there.md").source, DocSource::Main);
}

#[test]
fn a_worktree_document_missing_or_older_in_main_is_marked_not_in_main() {
    let repo = project();
    let wt = repo.worktree("feature");
    write_aged(&wt, "odd/only-here.md", "a\n", 100);
    write_aged(&wt, "odd/older-there.md", "new\n", 100);
    write_aged(repo.path(), "odd/older-there.md", "old\n", 500);
    write_aged(&wt, "odd/newer-there.md", "old\n", 500);
    write_aged(repo.path(), "odd/newer-there.md", "new\n", 100);
    write_aged(&wt, "odd/equal.md", "same\n", 100);
    write_aged(repo.path(), "odd/equal.md", "same\n", 100);
    let list = listing(&wt);
    assert!(entry(&list, "odd/only-here.md").not_in_main);
    assert!(entry(&list, "odd/older-there.md").not_in_main);
    assert!(!entry(&list, "odd/newer-there.md").not_in_main);
    assert!(!entry(&list, "odd/equal.md").not_in_main);
}

#[test]
fn a_versioned_document_is_never_marked_not_in_main() {
    let repo = versioned_project();
    let wt = repo.worktree("feature");
    fs::write(wt.join("odd/guide.md"), "# Guide, edited\n").unwrap();
    fs::write(wt.join("odd/new.md"), "new\n").unwrap();
    git_add_commit(&wt, "odd/new.md");
    let list = listing(&wt);
    assert!(!entry(&list, "odd/guide.md").not_in_main);
    assert!(!entry(&list, "odd/new.md").not_in_main);
}

fn git_add_commit(checkout: &Path, path: &str) {
    kyra_git(checkout, &["add", path]);
    kyra_git(checkout, &["commit", "-q", "-m", "docs"]);
}

fn kyra_git(dir: &Path, args: &[&str]) -> String {
    common::repo::git_in(dir, args)
}

#[test]
fn the_document_sharing_the_sol_number_comes_first_even_if_older() {
    let repo = project();
    let wt = repo.worktree("sol-8000-sso-lookup");
    write_aged(
        repo.path(),
        "odd/tasks/sol-8000-sso-user-lookup.md",
        "# Lookup\n",
        5000,
    );
    write_aged(repo.path(), "odd/tasks/other.md", "# Other\n", 10);
    let list = listing(&wt);
    assert_eq!(list[0].path, "odd/tasks/sol-8000-sso-user-lookup.md");
    assert!(list[0].matches);
    assert!(!entry(&list, "odd/tasks/other.md").matches);
}

#[test]
fn the_document_naming_the_branch_in_its_header_matches() {
    let repo = project();
    let wt = repo.worktree("kyra-review-docs");
    let mut late = "filler\n".repeat(15);
    late.push_str("kyra-review-docs\n");
    write_aged(
        repo.path(),
        "odd/early.md",
        "# Notes\nWorks on kyra-review-docs today\n",
        100,
    );
    write_aged(repo.path(), "odd/late.md", &late, 50);
    write_aged(
        repo.path(),
        "odd/part.md",
        "# Notes\nkyra-review-docs-v2 is another\n",
        40,
    );
    let list = listing(&wt);
    assert!(entry(&list, "odd/early.md").matches);
    assert!(
        !entry(&list, "odd/late.md").matches,
        "line 16 is outside the header"
    );
    assert!(!entry(&list, "odd/part.md").matches, "whole words only");
}

#[test]
fn sol_807_does_not_match_sol_8073() {
    let repo = project();
    let wt = repo.worktree("sol-807-short");
    write_aged(repo.path(), "odd/sol-8073-long.md", "# Long\n", 100);
    write_aged(repo.path(), "odd/sol-807-short-doc.md", "# Short\n", 200);
    let list = listing(&wt);
    assert!(!entry(&list, "odd/sol-8073-long.md").matches);
    assert!(entry(&list, "odd/sol-807-short-doc.md").matches);
    let groups = |text| sol_numbers(text).into_iter().collect::<Vec<_>>();
    assert_eq!(groups("qa-sol-3810-8010-2899"), ["2899", "3810", "8010"]);
    assert_eq!(groups("SOL-807 and Sol 8073"), ["807", "8073"]);
    assert!(groups("sol-12 sol-123456 console-1234").is_empty());
}

#[test]
fn on_the_base_branch_nothing_matches_by_branch_name() {
    let repo = project();
    write_aged(
        repo.path(),
        "odd/notes.md",
        "# Notes\nmain is the branch name here\n",
        100,
    );
    let list = listing(repo.path());
    assert!(!entry(&list, "odd/notes.md").matches);
    assert_eq!(entry(&list, "odd/notes.md").source, DocSource::Main);
}

#[test]
fn a_new_worktrees_fresh_mtimes_do_not_make_versioned_docs_recent() {
    let repo = versioned_project();
    let wt = repo.worktree("feature");
    let list = listing(&wt);
    assert_eq!(entry(&list, "odd/guide.md").recent_ms, None);
    fs::write(wt.join("odd/guide.md"), "# Guide, edited\n").unwrap();
    let list = listing(&wt);
    assert!(entry(&list, "odd/guide.md").recent_ms.is_some());
}

#[test]
fn a_versioned_doc_compares_with_the_base_and_an_ignored_one_with_its_other_copy() {
    let repo = project();
    let wt = repo.worktree("feature");
    fs::write(wt.join("docs/guide.md"), "# Guide, edited\n").unwrap();
    let versioned = view(&wt, "docs/guide.md", None, DocSource::Worktree, None).unwrap();
    assert_eq!(versioned.text, "# Guide, edited\n");
    assert_eq!(versioned.before.as_deref(), Some("# Guide\n"));
    assert_eq!(versioned.against, Some(Against::Base));

    write_aged(repo.path(), "odd/plan.md", "main copy\n", 100);
    write_aged(&wt, "odd/plan.md", "worktree copy\n", 50);
    let here = view(
        &wt,
        "odd/plan.md",
        None,
        DocSource::Worktree,
        Some("seen first\n"),
    )
    .unwrap();
    assert_eq!(
        (here.text.as_str(), here.before.as_deref()),
        ("worktree copy\n", Some("main copy\n"))
    );
    assert_eq!(here.against, Some(Against::Main));
    let there = view(&wt, "odd/plan.md", None, DocSource::Main, None).unwrap();
    assert_eq!(
        (there.text.as_str(), there.before.as_deref()),
        ("main copy\n", Some("worktree copy\n"))
    );
    assert_eq!(there.against, Some(Against::Worktree));
}

#[test]
fn a_versioned_doc_read_without_a_base_compares_with_the_usual_base_of_its_checkout() {
    let repo = project();
    let wt = repo.worktree("feature");
    fs::write(wt.join("docs/guide.md"), "# Guide, edited\n").unwrap();
    let state = ReviewState::default();
    let root = wt.to_str().unwrap();
    let none = state
        .doc(
            "lane",
            root,
            None,
            "docs/guide.md",
            None,
            DocSource::Worktree,
        )
        .unwrap();
    assert_eq!(none.text, "# Guide, edited\n");
    assert_eq!(none.before.as_deref(), Some("# Guide\n"));
    assert_eq!(none.against, Some(Against::Base));
    let base = base_of(&wt);
    let given = state
        .doc(
            "lane",
            root,
            Some(&base),
            "docs/guide.md",
            None,
            DocSource::Worktree,
        )
        .unwrap();
    assert_eq!(
        (given.text, given.before, given.against),
        (none.text, none.before, none.against)
    );
}

#[test]
fn without_another_copy_it_compares_with_the_text_seen_at_first_open() {
    let repo = project();
    let wt = repo.worktree("feature");
    write_aged(&wt, "odd/plan.md", "now\n", 10);
    let shown = view(
        &wt,
        "odd/plan.md",
        None,
        DocSource::Worktree,
        Some("then\n"),
    )
    .unwrap();
    assert_eq!(shown.before.as_deref(), Some("then\n"));
    assert_eq!(shown.against, Some(Against::Opened));
    let unknown = view(&wt, "odd/plan.md", None, DocSource::Worktree, None).unwrap();
    assert_eq!((unknown.before, unknown.against), (None, None));
}

#[test]
fn a_document_born_after_the_first_open_is_all_new() {
    let repo = project();
    let wt = repo.worktree("feature");
    let wt_text = wt.to_str().unwrap();
    let state = ReviewState::default();
    state.docs("lane", wt_text).expect("first open");
    write_aged(&wt, "odd/born.md", "late\n", 10);
    let shown = state
        .doc(
            "lane",
            wt_text,
            Some(&base_of(&wt)),
            "odd/born.md",
            None,
            DocSource::Worktree,
        )
        .unwrap();
    assert_eq!(shown.before.as_deref(), Some(""));
    assert_eq!(shown.against, Some(Against::Opened));
}

fn base_of(checkout: &Path) -> String {
    let repo = repo_at(checkout).expect("a checkout");
    changes(&git(), &repo.current.root)
        .expect("changes")
        .base
        .commit
}

#[test]
fn a_document_path_outside_the_checkout_is_refused() {
    let repo = project();
    let wt = repo.worktree("feature");
    let outside = repo.path().join("odd/secret.md");
    fs::create_dir_all(outside.parent().unwrap()).unwrap();
    fs::write(&outside, "secret\n").unwrap();
    for bad in [
        "../repo/odd/secret.md",
        "odd/../../repo/odd/secret.md",
        "/etc/hosts",
        "./docs/guide.md",
        ".git/config",
    ] {
        assert!(
            view(&wt, bad, None, DocSource::Worktree, None).is_err(),
            "{bad}"
        );
    }
    assert!(view(
        &wt,
        "docs/guide.md",
        Some("../x.md"),
        DocSource::Worktree,
        None
    )
    .is_err());
}

#[test]
fn a_renamed_document_compares_with_its_old_text() {
    let repo = versioned_project();
    let wt = repo.worktree("feature");
    kyra_git(&wt, &["mv", "odd/guide.md", "odd/manual.md"]);
    fs::write(wt.join("odd/manual.md"), "# Guide\nmore\n").unwrap();
    git_add_commit(&wt, "odd/manual.md");
    let repo_at_wt = repo_at(&wt).unwrap();
    let list = changes(&git(), &repo_at_wt.current.root).unwrap();
    let renamed = docs(&git(), &repo_at_wt, &list).unwrap();
    let manual = entry(&renamed, "odd/manual.md");
    assert_eq!(manual.old_path.as_deref(), Some("odd/guide.md"));
    let shown = view(
        &wt,
        "odd/manual.md",
        manual.old_path.as_deref(),
        DocSource::Worktree,
        None,
    )
    .unwrap();
    assert_eq!(shown.before.as_deref(), Some("# Guide\n"));
    assert_eq!(shown.against, Some(Against::Base));
}

#[test]
fn a_document_under_a_linked_folder_is_not_read() {
    let repo = project();
    let wt = repo.worktree("feature");
    let outside = repo.path().join("..").join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.md"), "secret\n").unwrap();
    fs::create_dir_all(wt.join("odd")).unwrap();
    symlink(&outside, wt.join("odd/linked")).unwrap();
    symlink(outside.join("secret.md"), wt.join("odd/link.md")).unwrap();
    fs::create_dir_all(wt.join("docs")).unwrap();
    let list = listing(&wt);
    assert!(
        list.iter()
            .all(|e| !e.path.contains("secret") && e.path != "odd/link.md"),
        "{:?}",
        paths(&list)
    );
    for path in ["odd/linked/secret.md", "odd/link.md"] {
        assert!(
            view(&wt, path, None, DocSource::Worktree, None).is_err(),
            "{path}"
        );
    }
    // Neither is a linked `odd/` itself.
    let other = repo.worktree("other");
    fs::remove_dir_all(other.join("odd")).ok();
    symlink(&outside, other.join("odd")).unwrap();
    assert!(listing(&other).iter().all(|e| !e.path.contains("secret")));
}

#[test]
fn an_accented_document_is_paired_in_both_unicode_forms() {
    let repo = project();
    let wt = repo.worktree("feature");
    let composed = "odd/dise\u{f1}o.md";
    let apart = "odd/dise\u{6e}\u{303}o.md";
    write_aged(repo.path(), apart, "same\n", 100);
    write_aged(&wt, composed, "same\n", 100);
    let list = listing(&wt);
    let found: Vec<&DocEntry> = list
        .iter()
        .filter(|e| e.path.starts_with("odd/dise"))
        .collect();
    assert_eq!(found.len(), 1, "{:?}", paths(&list));
    assert_eq!(found[0].path, composed);
    assert_eq!(found[0].source, DocSource::Main);
    // Opened by its real name on the disk, which holds it apart.
    let shown = view(&wt, composed, None, DocSource::Main, None).unwrap();
    assert_eq!(shown.text, "same\n");
}

#[test]
fn a_document_that_cannot_be_read_does_not_fail_the_list() {
    let repo = project();
    let wt = repo.worktree("feature");
    write_aged(repo.path(), "odd/locked.md", "aaaa\n", 100);
    write_aged(&wt, "odd/locked.md", "bbbb\n", 50);
    write_aged(&wt, "odd/fine.md", "fine\n", 50);
    fs::set_permissions(wt.join("odd/locked.md"), fs::Permissions::from_mode(0o000)).unwrap();
    let list = listing(&wt);
    assert!(list.iter().any(|e| e.path == "odd/fine.md"));
    fs::set_permissions(wt.join("odd/locked.md"), fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn a_refresh_reuses_the_list_review_changes_just_made_for_that_root() {
    let repo = project();
    let wt = repo.worktree("feature");
    let other = repo.worktree("other");
    let (wt_text, other_text) = (wt.to_str().unwrap(), other.to_str().unwrap());
    let state = ReviewState::default();
    state.changes(wt_text).expect("changes");
    // Made after the list: a changed document outside `odd/` and `docs/`, which only the list names.
    fs::write(wt.join("LATE.md"), "late\n").unwrap();
    let reused = state.docs("lane", wt_text).unwrap();
    assert!(
        reused.iter().all(|e| e.path != "LATE.md"),
        "the list was made again"
    );
    // The list is used once; without one, or with another root's, the answer is made fresh.
    let fresh = state.docs("lane", wt_text).unwrap();
    assert!(fresh.iter().any(|e| e.path == "LATE.md"));
    fs::write(other.join("OTHER.md"), "other\n").unwrap();
    state.changes(other_text).expect("changes");
    fs::write(wt.join("LATER.md"), "later\n").unwrap();
    let fresh = state.docs("lane", wt_text).unwrap();
    assert!(fresh.iter().any(|e| e.path == "LATER.md"));
    let reused = state.docs("lane", other_text).unwrap();
    assert!(reused.iter().any(|e| e.path == "OTHER.md"));
}

#[test]
fn baselines_are_kept_per_lane_and_dropped_by_forget() {
    let repo = project();
    let wt = repo.worktree("feature");
    let wt_text = wt.to_str().unwrap();
    let base = base_of(&wt);
    write_aged(&wt, "odd/plan.md", "one\n", 100);
    let state = ReviewState::default();
    state.docs("a", wt_text).unwrap();
    fs::write(wt.join("odd/plan.md"), "two\n").unwrap();
    let before = |lane: &str| {
        state
            .doc(
                lane,
                wt_text,
                Some(&base),
                "odd/plan.md",
                None,
                DocSource::Worktree,
            )
            .unwrap()
            .before
    };
    assert_eq!(before("a").as_deref(), Some("one\n"));
    assert_eq!(before("b"), None, "another lane has seen nothing");
    state.forget("a");
    assert_eq!(before("a"), None);
    state.docs("a", wt_text).unwrap();
    assert_eq!(before("a").as_deref(), Some("two\n"), "a new first open");
}

#[test]
fn a_baseline_over_its_cap_is_never_taken_for_a_new_document() {
    let repo = project();
    let wt = repo.worktree("feature");
    let wt_text = wt.to_str().unwrap();
    let base = base_of(&wt);
    // 5 x 1.9 MiB: four fit in 8 MiB, the last does not.
    let big = "x".repeat(1_900_000);
    for n in 0..5 {
        write_aged(&wt, &format!("odd/big-{n}.md"), &big, 100 - n);
    }
    let state = ReviewState::default();
    state.docs("lane", wt_text).unwrap();
    let before = |path: &str| {
        state
            .doc(
                "lane",
                wt_text,
                Some(&base),
                path,
                None,
                DocSource::Worktree,
            )
            .unwrap()
            .before
    };
    let kept = (0..5)
        .filter(|n| before(&format!("odd/big-{n}.md")).is_some())
        .count();
    assert_eq!(kept, 4);
    // A document born later is new; one whose text was not kept is not.
    write_aged(&wt, "odd/born.md", "late\n", 10);
    assert_eq!(before("odd/born.md").as_deref(), Some(""));
}

/// The paths the code list shows for `checkout`.
fn code(checkout: &Path) -> Vec<String> {
    let root = repo_at(checkout).expect("a checkout").current.root;
    ReviewState::default()
        .changes(root.to_str().unwrap())
        .expect("changes")
        .files
        .into_iter()
        .map(|file| file.path)
        .collect()
}

#[test]
fn a_document_is_in_one_place_only_by_whether_git_versions_it() {
    let repo = TestRepo::new();
    repo.write("docs/guide.md", "# Guide\n");
    repo.write("odd/plan.md", "# Plan\n");
    repo.write("odd/same.md", "# Same\n");
    repo.commit("base");
    let wt = repo.worktree("feature");
    fs::write(wt.join("docs/guide.md"), "# Guide, edited\n").unwrap();
    fs::write(wt.join("docs/decision.md"), "# Not in git\n").unwrap();
    fs::write(wt.join("NOTES.md"), "# Not in git either\n").unwrap();
    fs::write(wt.join("odd/plan.md"), "# Plan, edited\n").unwrap();
    fs::write(wt.join("app.ts"), "1\n").unwrap();
    assert_eq!(code(&wt), ["app.ts", "docs/guide.md"]);
    let list = listing(&wt);
    let mut listed = paths(&list);
    listed.sort_unstable();
    assert_eq!(
        listed,
        [
            "NOTES.md",
            "docs/decision.md",
            "docs/guide.md",
            "odd/plan.md",
            "odd/same.md"
        ]
    );
    for path in ["NOTES.md", "docs/decision.md", "odd/plan.md"] {
        assert!(entry(&list, path).changed, "{path}");
    }
    assert!(!entry(&list, "odd/same.md").changed);
}

#[test]
fn the_versioned_documentation_of_the_repo_is_listed_but_never_taken_for_the_lanes() {
    let repo = TestRepo::new();
    repo.write("README.md", "# Readme\n");
    repo.write("SOL/SOL-1234/scope.md", "# Scope\n");
    repo.write("docs/WIKI.md", "# Wiki\n");
    repo.write("app.ts", "0\n");
    repo.commit("base");
    let wt = repo.worktree("sol-1234");
    fs::write(wt.join("docs/WIKI.md"), "# Wiki of sol-1234\n").unwrap();
    fs::write(wt.join("app.ts"), "1\n").unwrap();
    assert_eq!(code(&wt), ["app.ts", "docs/WIKI.md"]);
    let list = listing(&wt);
    for path in ["README.md", "SOL/SOL-1234/scope.md", "docs/WIKI.md"] {
        let found = entry(&list, path);
        assert!(!found.changed && found.recent_ms.is_none(), "{path}");
        assert!(!found.matches || path.contains("1234"), "{path}");
    }
    assert!(entry(&list, "SOL/SOL-1234/scope.md").matches);
    assert_eq!(entry(&list, "docs/WIKI.md").source, DocSource::Worktree);
}

#[test]
fn a_document_that_cannot_be_read_as_one_stays_in_the_code() {
    let repo = TestRepo::new();
    repo.write("odd/gone.md", "# Gone\n");
    repo.write("odd/linked.md", "# Linked\n");
    repo.commit("base");
    let wt = repo.worktree("feature");
    fs::remove_file(wt.join("odd/gone.md")).unwrap();
    fs::remove_file(wt.join("odd/linked.md")).unwrap();
    symlink("elsewhere.md", wt.join("odd/linked.md")).unwrap();
    assert_eq!(code(&wt), ["odd/gone.md", "odd/linked.md"]);
    assert!(listing(&wt).is_empty());
}

#[test]
fn a_mark_takes_the_documents_shown_with_it() {
    let repo = TestRepo::new();
    repo.write("odd/plan.md", "# Plan\n");
    repo.commit("base");
    let wt = repo.worktree("feature");
    fs::write(wt.join("odd/plan.md"), "# Plan, edited\n").unwrap();
    fs::write(wt.join("docs.md"), "# New\n").unwrap();
    let root = repo_at(&wt).unwrap().current.root;
    let root = root.to_str().unwrap();
    let state = ReviewState::default();
    let list = state.changes(root).unwrap();
    assert!(list.files.is_empty());
    let shown: Vec<Shown> = list
        .documents
        .iter()
        .map(|file| Shown {
            path: file.path.clone(),
            stamp: file.stamp.clone(),
        })
        .collect();
    assert_eq!(shown.len(), 2);
    state.mark(root, list.head.as_deref(), &shown).unwrap();
    assert!(state.changes(root).unwrap().documents.is_empty());
    assert!(state
        .docs("a", root)
        .unwrap()
        .iter()
        .all(|doc| !doc.changed));
}
