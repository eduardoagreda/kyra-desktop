//! A review stays until the author marks it as reviewed: what Kyra remembers of each checkout, against real
//! repositories and a store folder of the test's own.

use kyra_desktop_lib::commands::review::ReviewState;
use kyra_desktop_lib::review::changes::changes;
use kyra_desktop_lib::review::docs::DocSource;
use kyra_desktop_lib::review::reviewed::{mark, remembered_changes_between, Reviewed, Shown};
use kyra_desktop_lib::review::{Changes, Git};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

mod common;
use common::repo::TestRepo;

fn git() -> Git {
    Git::locate().expect("git is installed")
}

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

#[test]
fn a_commit_on_main_stays_to_be_read() {
    let (dir, repo) = (store(), TestRepo::new());
    let state = ReviewState::with_store(dir.path());
    repo.write("b.ts", "one\n");
    repo.commit("base");
    assert!(paths(&list(&state, &repo)).is_empty());
    repo.write("a.ts", "x\n");
    repo.commit("add a");
    let after = list(&state, &repo);
    assert_eq!(paths(&after), ["a.ts"]);
    assert!(after.base.unusual);
}

#[test]
fn the_first_commit_of_a_repo_stays_to_be_read() {
    let (dir, repo) = (store(), TestRepo::new());
    let state = ReviewState::with_store(dir.path());
    repo.write("a.ts", "x\n");
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
    repo.commit("first");
    let after = list(&state, &repo);
    assert_eq!(paths(&after), ["a.ts"]);
    assert!(after.base.unusual);
    repo.write("b.ts", "y\n");
    repo.commit("second");
    let after = list(&state, &repo);
    assert_eq!(paths(&after), ["a.ts", "b.ts"]);
    mark_all(&state, &repo, &after);
    assert!(paths(&list(&state, &repo)).is_empty());
}

#[test]
fn what_was_marked_before_the_first_commit_stays_away_after_it() {
    let (dir, repo) = (store(), TestRepo::new());
    let state = ReviewState::with_store(dir.path());
    repo.write("a.ts", "x\n");
    let before = list(&state, &repo);
    mark_all(&state, &repo, &before);
    repo.write("b.ts", "y\n");
    repo.commit("first");
    assert_eq!(paths(&list(&state, &repo)), ["b.ts"]);
}

#[test]
fn a_merge_into_main_stays_to_be_read() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "feature"]);
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
}

#[test]
fn a_fast_forward_merge_stays_to_be_read() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    list(&state, &repo);
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "-q", "--ff-only", "feature"]);
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
}

#[test]
fn a_new_branch_from_unread_main_stays_to_be_read() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    list(&state, &repo);
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "-q", "--ff-only", "feature"]);
    repo.git(&["checkout", "-q", "-b", "next"]);
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
}

#[test]
fn what_is_remembered_survives_a_new_state_on_the_same_folder() {
    let (dir, repo) = (store(), TestRepo::new());
    repo.write("b.ts", "one\n");
    repo.commit("base");
    list(&ReviewState::with_store(dir.path()), &repo);
    repo.write("a.ts", "x\n");
    repo.commit("add a");
    assert_eq!(
        paths(&list(&ReviewState::with_store(dir.path()), &repo)),
        ["a.ts"]
    );
}

#[test]
fn marking_clears_the_committed_and_the_uncommitted_at_once() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    repo.write("c.ts", "new\n");
    let before = list(&state, &repo);
    assert_eq!(paths(&before), ["a.ts", "c.ts"]);
    mark_all(&state, &repo, &before);
    let after = list(&state, &repo);
    assert!(paths(&after).is_empty(), "{:?}", after.files);
    assert_eq!(after.head, before.head);
}

#[test]
fn a_marked_uncommitted_file_stays_away_when_committed_and_returns_when_edited() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    repo.write("c.ts", "new\n");
    let before = list(&state, &repo);
    mark_all(&state, &repo, &before);
    repo.commit("add c");
    assert!(paths(&list(&state, &repo)).is_empty());
    repo.write("c.ts", "new\nmore\n");
    let edited = list(&state, &repo);
    assert_eq!(paths(&edited), ["c.ts"]);
    assert!(edited.files[0].uncommitted);
}

#[test]
fn only_what_was_shown_is_marked() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    repo.write("c.ts", "new\n");
    repo.write("d.ts", "new\n");
    let before = list(&state, &repo);
    // After the screen was drawn: a commit, a new file and a file that changed.
    repo.write("e.ts", "later\n");
    repo.commit("add e");
    repo.write("f.ts", "later\n");
    repo.write("d.ts", "changed meanwhile\n");
    mark_all(&state, &repo, &before);
    assert_eq!(paths(&list(&state, &repo)), ["d.ts", "e.ts", "f.ts"]);
}

#[test]
fn a_deleted_marked_file_stays_away_until_it_is_back() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    fs::remove_file(repo.path().join("b.ts")).unwrap();
    let before = list(&state, &repo);
    assert_eq!(paths(&before), ["a.ts", "b.ts"]);
    mark_all(&state, &repo, &before);
    assert!(paths(&list(&state, &repo)).is_empty());
    repo.write("b.ts", "back, and different\n");
    assert_eq!(paths(&list(&state, &repo)), ["b.ts"]);
}

#[test]
fn a_rebase_onto_a_moved_main_shows_only_the_branch() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("m.ts", "main moved\n");
    repo.commit("main moves");
    repo.git(&["checkout", "-q", "feature"]);
    repo.git(&["rebase", "-q", "main"]);
    assert_eq!(paths(&list(&state, &repo)), ["a.ts"]);
}

#[test]
fn the_first_sight_of_a_checkout_has_todays_base() {
    let (dir, repo) = (store(), feature());
    repo.write("c.ts", "new\n");
    let first = list(&ReviewState::with_store(dir.path()), &repo);
    let usual = changes(&git(), repo.path()).expect("changes");
    assert_eq!(first.base.commit, usual.base.commit);
    assert_eq!(first.base.label, usual.base.label);
    assert!(!first.base.unusual);
    assert_eq!(first.files, usual.files);
    assert_eq!(first.head, Some(repo.git(&["rev-parse", "HEAD"])));
}

#[test]
fn a_store_that_cannot_be_read_is_no_records_and_never_fails_the_review() {
    let (dir, repo) = (store(), feature());
    fs::write(dir.path().join("reviewed.json"), "{ not json").unwrap();
    let state = ReviewState::with_store(dir.path());
    let before = list(&state, &repo);
    assert_eq!(paths(&before), ["a.ts"]);
    mark_all(&state, &repo, &before);
    assert!(paths(&list(&state, &repo)).is_empty());
}

#[test]
fn a_store_of_a_newer_version_is_used_as_empty_and_never_overwritten() {
    let (dir, repo) = (store(), feature());
    let newer = r#"{"version":99,"checkouts":[{"something":"new"}]}"#;
    fs::write(dir.path().join("reviewed.json"), newer).unwrap();
    let state = ReviewState::with_store(dir.path());
    let before = list(&state, &repo);
    assert_eq!(paths(&before), ["a.ts"]);
    mark_all(&state, &repo, &before);
    // In memory the mark still holds.
    assert!(paths(&list(&state, &repo)).is_empty());
    assert_eq!(
        fs::read_to_string(dir.path().join("reviewed.json")).unwrap(),
        newer
    );
}

#[test]
fn a_head_that_is_not_head_or_one_of_its_ancestors_is_refused() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    let before = list(&state, &repo);
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["checkout", "-q", "-b", "other"]);
    repo.write("o.ts", "o\n");
    repo.commit("other");
    let stranger = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "-q", "feature"]);
    for head in [stranger.as_str(), "main", "HEAD", "nonsense", ""] {
        assert!(state.mark(text(&repo), Some(head), &[]).is_err(), "{head}");
    }
    assert_eq!(paths(&list(&state, &repo)), paths(&before));
}

#[test]
fn nothing_is_written_to_the_repo() {
    let (dir, repo) = (store(), feature());
    repo.write("c.ts", "new\n");
    let state = ReviewState::with_store(dir.path());
    list(&state, &repo);
    let before = tree(&repo.path().join(".git"));
    let listed = list(&state, &repo);
    mark_all(&state, &repo, &listed);
    list(&state, &repo);
    assert_eq!(tree(&repo.path().join(".git")), before);
    assert!(!repo.path().join("reviewed.json").exists());
}

/// Every file under `dir` with its size and modification time.
fn tree(dir: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder).unwrap().flatten() {
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                pending.push(entry.path());
            } else {
                let name = entry.path().display().to_string();
                found.push((name, meta.len(), meta.modified().unwrap()));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn listing_again_writes_nothing_and_the_default_state_never_touches_a_folder() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    list(&state, &repo);
    let file = dir.path().join("reviewed.json");
    let first = fs::metadata(&file)
        .expect("the first sight is kept")
        .modified();
    for _ in 0..3 {
        list(&state, &repo);
    }
    assert_eq!(fs::metadata(&file).unwrap().modified().ok(), first.ok());

    let untouched = store();
    std::env::set_var("KYRA_HOME", untouched.path());
    let loose = ReviewState::default();
    let before = list(&loose, &repo);
    mark_all(&loose, &repo, &before);
    assert_eq!(fs::read_dir(untouched.path()).unwrap().count(), 0);
}

#[test]
fn marking_makes_the_first_open_texts_of_the_checkout_start_again() {
    let (dir, repo) = (store(), feature());
    repo.write(".gitignore", "odd/\n");
    repo.write("odd/plan.md", "then\n");
    let state = ReviewState::with_store(dir.path());
    let root = repo.path().canonicalize().unwrap();
    let root = root.to_str().unwrap();
    state.docs("lane", root).expect("first open");
    repo.write("odd/plan.md", "now\n");
    let base = list(&state, &repo).base.commit;
    let open = |lane: &str| {
        state
            .doc(
                lane,
                root,
                Some(&base),
                "odd/plan.md",
                None,
                DocSource::Worktree,
            )
            .unwrap()
            .before
    };
    assert_eq!(open("lane").as_deref(), Some("then\n"));
    let listed = list(&state, &repo);
    mark_all(&state, &repo, &listed);
    state.docs("lane", root).expect("open again");
    assert_eq!(open("lane").as_deref(), Some("now\n"));
}

#[test]
fn a_listing_that_started_before_a_mark_neither_undoes_it_nor_shows_what_it_marked() {
    let (dir, repo) = (store(), feature());
    let reviewed = Reviewed::at(dir.path());
    repo.write("c.ts", "new\n");
    let first = remembered_changes_between(&git(), repo.path(), &reviewed, &mut || {}).unwrap();
    assert_eq!(paths(&first), ["a.ts", "c.ts"]);
    let mut marked = false;
    let during = remembered_changes_between(&git(), repo.path(), &reviewed, &mut || {
        if !std::mem::replace(&mut marked, true) {
            mark(
                &git(),
                repo.path(),
                &reviewed,
                first.head.as_deref(),
                &shown(&first),
            )
            .expect("mark");
        }
    })
    .unwrap();
    assert!(paths(&during).is_empty(), "{:?}", during.files);
    // The store kept the mark: a later listing, and a new store on the same folder, agree.
    let later = remembered_changes_between(&git(), repo.path(), &reviewed, &mut || {}).unwrap();
    assert!(paths(&later).is_empty());
    let reopened = Reviewed::at(dir.path());
    let again = remembered_changes_between(&git(), repo.path(), &reopened, &mut || {}).unwrap();
    assert!(paths(&again).is_empty());
}

#[test]
fn a_marked_file_that_becomes_executable_comes_back() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    repo.write("run.sh", "echo\n");
    let before = list(&state, &repo);
    mark_all(&state, &repo, &before);
    assert!(paths(&list(&state, &repo)).is_empty());
    let file = repo.path().join("run.sh");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(paths(&list(&state, &repo)), ["run.sh"]);
}

#[test]
fn the_whole_branch_can_be_seen_after_a_mark_and_seeing_it_marks_nothing() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    repo.write("loose.ts", "y\n");
    let before = list(&state, &repo);
    mark_all(&state, &repo, &before);
    assert!(paths(&list(&state, &repo)).is_empty());
    let saved = fs::read(dir.path().join("reviewed.json")).expect("saved");

    let whole = state.whole_changes(text(&repo)).expect("whole branch");
    assert_eq!(paths(&whole), ["a.ts", "loose.ts"]);
    assert_eq!(whole.base.label.as_deref(), Some("main"));
    assert!(!whole.base.unusual);
    let after = fs::read(dir.path().join("reviewed.json")).expect("saved");
    assert_eq!(after, saved);
    assert!(paths(&list(&state, &repo)).is_empty());
}

#[test]
fn a_document_of_the_branch_is_of_the_lane_again_in_the_whole_branch() {
    let (dir, repo) = (store(), feature());
    let state = ReviewState::with_store(dir.path());
    repo.write("odd/plan.md", "# Plan\n");
    repo.commit("plan");
    mark_all(&state, &repo, &list(&state, &repo));
    let changed = |state: &ReviewState| {
        let docs = state.docs("lane", text(&repo)).expect("docs");
        docs.iter()
            .any(|doc| doc.path == "odd/plan.md" && doc.changed)
    };
    list(&state, &repo);
    assert!(!changed(&state));
    let whole = state.whole_changes(text(&repo)).expect("whole branch");
    assert_eq!(paths(&whole), ["a.ts"]);
    assert!(changed(&state));
}
