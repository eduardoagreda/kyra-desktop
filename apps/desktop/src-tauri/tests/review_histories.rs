//! Branches that come and go, and commits that are rewritten: what was shown and not marked stays in the review.
#![cfg(unix)]

use kyra_desktop_lib::commands::review::ReviewState;
use kyra_desktop_lib::review::reviewed::Shown;
use kyra_desktop_lib::review::Changes;
use tempfile::TempDir;

mod common;
use common::repo::TestRepo;

fn text(repo: &TestRepo) -> &str {
    repo.path().to_str().expect("utf-8 path")
}

fn list(state: &ReviewState, repo: &TestRepo) -> Changes {
    state.changes(text(repo)).expect("changes")
}

fn paths(list: &Changes) -> Vec<&str> {
    list.files.iter().map(|f| f.path.as_str()).collect()
}

/// What the screen sends when the author marks: the uncommitted files with their stamps.
fn shown(list: &Changes) -> Vec<Shown> {
    list.files
        .iter()
        .filter(|file| file.uncommitted)
        .map(|file| Shown {
            path: file.path.clone(),
            stamp: file.stamp.clone(),
        })
        .collect()
}

fn mark_all(state: &ReviewState, repo: &TestRepo, list: &Changes) {
    state
        .mark(text(repo), list.head.as_deref(), &shown(list))
        .expect("mark");
}

/// `main` with `b.ts`, then `feature` with one commit that adds `a.ts`.
fn feature() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("b.ts", "one\n");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("a.ts", "x\n");
    repo.commit("add a");
    repo
}

fn store() -> TempDir {
    tempfile::tempdir().expect("tempdir")
}

/// One file and one commit, both named `name`.
fn add(repo: &TestRepo, name: &str) {
    repo.write(&format!("{name}.ts"), "x\n");
    repo.commit(name);
}

/// `main` with `m0` read, and `m1` and `m2` still to be read.
fn unread_main(state: &ReviewState) -> TestRepo {
    let repo = TestRepo::new();
    add(&repo, "m0");
    assert!(paths(&list(state, &repo)).is_empty());
    add(&repo, "m1");
    add(&repo, "m2");
    assert_eq!(paths(&list(state, &repo)), ["m1.ts", "m2.ts"]);
    repo
}

#[test]
fn going_back_to_a_branch_keeps_the_unread_commits_under_it() {
    let dir = store();
    let state = ReviewState::with_store(dir.path());
    let repo = unread_main(&state);
    repo.git(&["checkout", "-q", "-b", "feat"]);
    add(&repo, "f1");
    list(&state, &repo);
    repo.git(&["checkout", "-q", "main"]);
    add(&repo, "m3");
    assert_eq!(paths(&list(&state, &repo)), ["m1.ts", "m2.ts", "m3.ts"]);
    repo.git(&["checkout", "-q", "feat"]);
    assert_eq!(paths(&list(&state, &repo)), ["f1.ts", "m1.ts", "m2.ts"]);
}

#[test]
fn visiting_a_branch_that_left_main_midway_keeps_what_is_unread_on_main() {
    let dir = store();
    let state = ReviewState::with_store(dir.path());
    let repo = unread_main(&state);
    repo.git(&["checkout", "-q", "-b", "fork"]);
    add(&repo, "k1");
    repo.git(&["checkout", "-q", "main"]);
    add(&repo, "m3");
    list(&state, &repo);
    repo.git(&["checkout", "-q", "fork"]);
    list(&state, &repo);
    repo.git(&["checkout", "-q", "main"]);
    assert_eq!(paths(&list(&state, &repo)), ["m1.ts", "m2.ts", "m3.ts"]);
}

#[test]
fn what_was_unread_on_a_branch_left_long_ago_comes_back_with_the_branch_that_holds_it() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
    // Another branch is seen in between, and `feature` gets to main without this checkout seeing it.
    repo.git(&["checkout", "-q", "-b", "old", "main"]);
    add(&repo, "o1");
    list(&state, &repo);
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "feature"]);
    repo.git(&["checkout", "-q", "-b", "next"]);
    add(&repo, "n1");
    let next = list(&state, &repo);
    assert_eq!(paths(&next), ["a.ts", "n1.ts"]);
}

#[test]
fn an_unread_commit_rewritten_under_a_new_branch_stays_to_be_read() {
    let (dir, repo) = (store(), TestRepo::new());
    let state = ReviewState::with_store(dir.path());
    add(&repo, "m0");
    list(&state, &repo);
    add(&repo, "m1");
    assert_eq!(paths(&list(&state, &repo)), ["m1.ts"]);
    // All of it before Kyra looks again: the same content, now in a commit with another id.
    repo.git(&["commit", "-q", "--amend", "-m", "m1 again"]);
    repo.git(&["checkout", "-q", "-b", "next"]);
    add(&repo, "n1");
    assert_eq!(paths(&list(&state, &repo)), ["m1.ts", "n1.ts"]);
}

#[test]
fn a_rebase_onto_a_main_that_changed_the_same_file_shows_only_the_branch() {
    let (dir, repo) = (store(), TestRepo::new());
    let state = ReviewState::with_store(dir.path());
    repo.write("both.ts", "1\n2\n3\n4\n5\n6\n7\n8\n9\n");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("both.ts", "1\n2\n3\n4\n5\n6\n7\n8\nbranch\n");
    repo.commit("branch");
    assert_eq!(paths(&list(&state, &repo)), ["both.ts"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("both.ts", "main\n2\n3\n4\n5\n6\n7\n8\n9\n");
    add(&repo, "m1");
    repo.git(&["checkout", "-q", "feature"]);
    repo.git(&["rebase", "-q", "main"]);
    let after = list(&state, &repo);
    assert_eq!(paths(&after), ["both.ts"]);
    assert!(!after.base.unusual);
}

#[test]
fn merging_a_moved_main_into_the_branch_shows_only_the_branch() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    list(&state, &repo);
    repo.git(&["checkout", "-q", "main"]);
    add(&repo, "m1");
    repo.git(&["checkout", "-q", "feature"]);
    repo.git(&["merge", "-q", "-m", "merge main", "main"]);
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
}

#[test]
fn a_visit_to_a_branch_without_commits_changes_nothing_on_the_way_back() {
    let dir = store();
    let state = ReviewState::with_store(dir.path());
    let repo = unread_main(&state);
    repo.git(&["checkout", "-q", "--orphan", "empty"]);
    list(&state, &repo);
    repo.git(&["checkout", "-q", "-f", "main"]);
    assert_eq!(paths(&list(&state, &repo)), ["m1.ts", "m2.ts"]);
}

#[test]
fn a_squashed_branch_stays_to_be_read_when_main_changes_the_same_file_again() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
    // All of it before Kyra looks again.
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "-q", "--squash", "feature"]);
    repo.commit("squashed");
    repo.write("a.ts", "x\nand more\n");
    repo.commit("again");
    repo.git(&["checkout", "-q", "-b", "next"]);
    add(&repo, "n1");
    assert_eq!(paths(&list(&state, &repo)), ["a.ts", "n1.ts"]);
}

#[test]
fn a_branch_made_from_a_moved_main_shows_only_itself_after_an_unread_one() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    list(&state, &repo);
    repo.git(&["checkout", "-q", "main"]);
    // The same file as the unread branch, with other content.
    repo.write("a.ts", "from main\n");
    repo.commit("main has its own a");
    repo.git(&["checkout", "-q", "-b", "next"]);
    add(&repo, "n1");
    assert_eq!(paths(&list(&state, &repo)), ["n1.ts"]);
}

/// Whatever the branches go through, a file that was shown and not marked is shown while the checkout has it. Each
/// commit adds one file of its own, so a file stands for its commit also after a rebase. The first commit of the repo is
/// never rewritten: that leaves two histories with nothing in common, where the review starts over.
#[test]
fn nothing_shown_and_unmarked_ever_goes_away() {
    let seeds = std::env::var("KYRA_REVIEW_SEEDS").map_or(4, |n| n.parse().expect("a number"));
    for seed in 1..=seeds {
        wander(seed);
    }
}

fn wander(seed: u64) {
    let (dir, repo) = (store(), TestRepo::new());
    let state = ReviewState::with_store(dir.path());
    let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut pick = move |n: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random >> 33) as usize % n
    };
    add(&repo, "start");
    list(&state, &repo);
    let mut branches = vec!["main".to_owned()];
    let mut unread = std::collections::BTreeSet::new();
    // A rewritten commit that was marked is shown again; what it adds was read all the same.
    let mut read = std::collections::BTreeSet::new();
    let mut story = Vec::new();
    for step in 0..30 {
        let other = branches[pick(branches.len())].clone();
        let name = format!("s{step}");
        story.push(match pick(9) {
            0..=2 => {
                add(&repo, &name);
                format!("commit {name}")
            }
            3 => {
                repo.git(&["checkout", "-q", "-b", &name, &other]);
                branches.push(name.clone());
                format!("branch {name} from {other}")
            }
            4 | 5 => {
                repo.git(&["checkout", "-q", &other]);
                format!("switch to {other}")
            }
            6 => {
                repo.git(&["merge", "-q", "-m", "merge", &other]);
                format!("merge {other}")
            }
            7 => {
                repo.git(&["rebase", "-q", &other]);
                format!("rebase on {other}")
            }
            _ if repo.git(&["rev-list", "--count", "HEAD"]) == "1" => "nothing".to_owned(),
            _ => {
                repo.git(&["commit", "-q", "--amend", "-m", &name]);
                format!("amend as {name}")
            }
        });
        // Some steps pass without Kyra looking.
        if pick(4) == 0 {
            continue;
        }
        story.push("look".to_owned());
        let seen = list(&state, &repo);
        let seen_paths = paths(&seen);
        for path in &unread {
            let path: &String = path;
            assert!(
                !repo.path().join(path).exists() || seen_paths.contains(&path.as_str()),
                "seed {seed}: {path} went away unread after {story:#?}"
            );
        }
        unread.extend(
            seen_paths
                .iter()
                .filter(|path| !read.contains(**path))
                .map(|path| (*path).to_owned()),
        );
        if pick(6) == 0 {
            mark_all(&state, &repo, &seen);
            assert!(paths(&list(&state, &repo)).is_empty());
            for path in seen_paths {
                unread.remove(path);
                read.insert(path.to_owned());
            }
            story.push("mark".to_owned());
        }
    }
}
