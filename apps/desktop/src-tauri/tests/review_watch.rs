//! The watcher of a reviewed checkout, against real repositories and the real file events of the system.

use kyra_desktop_lib::commands::review::{repos, ReviewState};
use kyra_desktop_lib::review::{file_view, Git, ReviewWatcher};
use kyra_gitdir::repo_at;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

mod common;
use common::repo::{git_in, TestRepo};
use common::{alive, wait_for};

const HEARD: Duration = Duration::from_secs(5);
const SILENCE: Duration = Duration::from_millis(1500);

fn git() -> Git {
    Git::locate().expect("git is installed")
}

/// A watched checkout, and the notifications it sent.
struct Watched {
    watcher: ReviewWatcher,
    calls: Receiver<()>,
    head: PathBuf,
}

impl Watched {
    fn new(root: &Path) -> Watched {
        Watched::with(git(), root)
    }

    fn with(git: Git, root: &Path) -> Watched {
        let repo = repo_at(root).expect("a checkout");
        let (tx, calls) = channel();
        let watcher = ReviewWatcher::start(git, &repo, move || {
            let _ = tx.send(());
        })
        .expect("watch");
        let head = repo.current.git_dir.join("HEAD");
        let watched = Watched {
            watcher,
            calls,
            head,
        };
        watched.fence();
        watched
    }

    /// Events come in order: once a write to `HEAD` is told, so is everything written before it.
    fn fence(&self) {
        fs::write(&self.head, fs::read(&self.head).expect("HEAD")).expect("write HEAD");
        self.hears("a write to HEAD");
        while self.calls.recv_timeout(Duration::from_millis(700)).is_ok() {}
    }

    fn hears(&self, what: &str) {
        assert!(self.calls.recv_timeout(HEARD).is_ok(), "{what} was missed");
    }

    /// Nothing is told, and it is not because the watcher went deaf.
    fn is_silent(&self, what: &str) {
        assert!(self.calls.recv_timeout(SILENCE).is_err(), "{what} was told");
        self.fence();
    }

    fn settle(&self) {
        while self.calls.recv_timeout(Duration::from_millis(700)).is_ok() {}
    }
}

fn ignoring(patterns: &str) -> TestRepo {
    let repo = TestRepo::new();
    repo.write(".gitignore", patterns);
    repo.write("a.ts", "one\n");
    repo.commit("base");
    repo
}

/// A `git` that runs `body` first; `$REAL` is the real one.
fn fake_git(dir: &Path, body: &str) -> Git {
    let bin = dir.join("git");
    let real = git().bin().display().to_string();
    fs::write(&bin, format!("#!/bin/sh\nREAL={real}\n{body}\n")).expect("write script");
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
    Git::new(bin, Duration::from_secs(10))
}

#[test]
fn an_edit_a_new_file_and_a_commit_each_notify() {
    let repo = ignoring("target/\n");
    for root in [repo.path().to_path_buf(), repo.worktree("wt")] {
        let watched = Watched::new(&root);
        fs::write(root.join("a.ts"), "two\n").expect("write");
        watched.hears("an edit");
        watched.settle();
        fs::write(root.join("Cargo.lock"), "new\n").expect("write");
        watched.hears("a new file");
        watched.settle();
        git_in(&root, &["add", "-A"]);
        watched.hears("staging");
        watched.settle();
        git_in(&root, &["commit", "-q", "-m", "more"]);
        watched.hears("a commit");
        watched.settle();
        git_in(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        watched.hears("a moved remote branch");
        watched.settle();
        git_in(&root, &["pack-refs", "--all"]);
        watched.hears("packed refs");
    }
}

#[test]
fn a_burst_of_writes_notifies_at_most_three_times_not_per_file() {
    let repo = ignoring("target/\n");
    let watched = Watched::new(repo.path());
    for i in 0..500 {
        repo.write(&format!("src/{i}.ts"), "x\n");
    }
    watched.hears("a burst");
    let mut calls = 1;
    while watched.calls.recv_timeout(SILENCE).is_ok() {
        calls += 1;
    }
    assert!((1..=3).contains(&calls), "{calls} notifications");
}

#[test]
fn constant_writes_notify_before_they_end() {
    let repo = ignoring("target/\n");
    let watched = Watched::new(repo.path());
    let start = Instant::now();
    while watched.calls.try_recv().is_err() {
        assert!(start.elapsed() < HEARD, "constant writes are never told");
        repo.write("a.ts", format!("{:?}\n", start.elapsed()));
        sleep(Duration::from_millis(50));
    }
}

#[test]
fn writes_in_an_ignored_folder_are_silent() {
    let repo = ignoring("target/\n*.log\n");
    let watched = Watched::new(repo.path());
    // Few enough for the Mac to keep every event however busy it is: losing some has to be told.
    for i in 0..300 {
        repo.write(&format!("target/debug/{i}/out.o"), "x\n");
    }
    repo.write("build.log", "x\n");
    watched.is_silent("a build");
    fs::remove_dir_all(repo.path().join("target")).expect("clean");
    watched.is_silent("cleaning a build");
}

#[test]
fn a_long_build_asks_git_once() {
    let repo = ignoring("target/\n");
    let tmp = tempfile::tempdir().expect("tempdir");
    let log = tmp.path().join("runs");
    let body = format!("echo \"$*\" >> '{}'\nexec $REAL \"$@\"", log.display());
    let watched = Watched::with(fake_git(tmp.path(), &body), repo.path());
    let runs = || fs::read_to_string(&log).map_or(0, |text| text.lines().count());
    repo.write("target/first.o", "x\n");
    wait_for("the first question", || runs() > 0);
    watched.settle();
    let before = runs();
    let start = Instant::now();
    let mut i = 0;
    while start.elapsed() < Duration::from_millis(5000) {
        i += 1;
        repo.write(&format!("target/{}/{i}.o", i % 50), "x\n");
        sleep(Duration::from_millis(2));
    }
    watched.is_silent("a long build");
    // What was learned is asked again from time to time.
    assert!(runs() - before <= 1, "{} runs", runs() - before);
}

#[test]
fn a_folder_that_stops_being_ignored_is_told_again() {
    let repo = ignoring("out/\n");
    let watched = Watched::new(repo.path());
    repo.write("out/a", "x\n");
    watched.is_silent("an ignored folder");
    repo.write(".gitignore", "target/\n");
    watched.hears("the ignore list");
    watched.settle();
    repo.write("out/a", "xy\n");
    watched.hears("a folder no longer ignored");
}

#[test]
fn an_exception_to_an_ignored_folders_content_notifies() {
    // The rules of the repo, those of the folder itself, the folder and its exception.
    let cases = [
        ("uploads/*\n!uploads/keep.txt\n", "", "uploads", "keep.txt"),
        (
            ".claude/*\n!.claude/settings.json\n",
            "",
            ".claude",
            "settings.json",
        ),
        ("", "*\n!.gitignore\n!keep.txt\n", "own", "keep.txt"),
    ];
    for (rules, own, folder, exception) in cases {
        let repo = ignoring(rules);
        if !own.is_empty() {
            repo.write(&format!("{folder}/.gitignore"), own);
        }
        repo.write(&format!("{folder}/first"), "x\n");
        let watched = Watched::new(repo.path());
        repo.write(&format!("{folder}/x"), "x\n");
        // Not `is_silent`: its write to `HEAD` would make the watcher forget what it has just learned.
        assert!(watched.calls.recv_timeout(SILENCE).is_err(), "ignored");
        for (what, text) in [("created", "one\n"), ("edited", "two\n")] {
            repo.write(&format!("{folder}/{exception}"), text);
            watched.hears(&format!("{folder}/{exception}, {what},"));
            watched.settle();
        }
    }
}

#[test]
fn a_folder_moved_in_or_out_with_an_exception_notifies() {
    let repo = ignoring("uploads/*\n!uploads/keep.txt\n");
    let outside = tempfile::tempdir_in(repo.path().parent().expect("parent")).expect("tempdir");
    let (away, here) = (outside.path().join("up"), repo.path().join("uploads"));
    fs::create_dir(&away).expect("mkdir");
    fs::write(away.join("keep.txt"), "one\n").expect("write");
    let watched = Watched::new(repo.path());
    fs::rename(&away, &here).expect("move in");
    watched.hears("a folder moved in");
    watched.settle();
    fs::rename(&here, &away).expect("move out");
    watched.hears("a folder moved out");
}

#[test]
fn a_removed_folder_comes_back_with_its_exception() {
    let repo = ignoring("uploads/*\n!uploads/keep.txt\n");
    repo.write("uploads/x", "x\n");
    let watched = Watched::new(repo.path());
    fs::remove_dir_all(repo.path().join("uploads")).expect("remove");
    assert!(watched.calls.recv_timeout(SILENCE).is_err(), "ignored");
    repo.write("uploads/keep.txt", "one\n");
    watched.hears("the exception, back");
}

#[test]
fn a_file_in_the_place_of_an_ignored_folder_notifies() {
    let repo = ignoring("out/\n");
    let watched = Watched::new(repo.path());
    repo.write("out/a", "x\n");
    assert!(watched.calls.recv_timeout(SILENCE).is_err(), "ignored");
    fs::remove_dir_all(repo.path().join("out")).expect("remove");
    repo.write("out", "now a file\n");
    watched.hears("a file where the folder was");
}

/// The option comes along when the folder of a repository is copied from a Mac; git only obeys it there.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_folder_with_its_accent_apart_is_another_one_whatever_the_repo_says() {
    let repo = ignoring("caf\u{e9}/\n");
    repo.git(&["config", "core.precomposeunicode", "true"]);
    let watched = Watched::new(repo.path());
    repo.write("caf\u{e9}/a", "x\n");
    watched.is_silent("the ignored folder");
    repo.write("cafe\u{301}/a", "x\n");
    watched.hears("a folder that only looks the same");
}

#[cfg(target_os = "macos")]
#[test]
fn an_ignored_folder_with_an_accent_is_silent_in_both_unicode_forms() {
    let repo = ignoring("caf\u{e9}/\n*.txt\n");
    repo.write("ma\u{f1}ana.txt", "one\n");
    repo.git(&["add", "-f", "ma\u{f1}ana.txt"]);
    repo.commit("tracked");
    let watched = Watched::new(repo.path());
    repo.write("cafe\u{301}/a", "x\n");
    watched.is_silent("a folder stored with its accent apart");
    // Tracked under the other form, so it counts although its pattern ignores it.
    fs::remove_file(repo.path().join("ma\u{f1}ana.txt")).expect("remove");
    watched.hears("a removal");
    watched.settle();
    repo.write("man\u{303}ana.txt", "two\n");
    watched.hears("a tracked file stored with its accent apart");
    // A repo that tells both forms apart ignores only the one in its list.
    repo.git(&["config", "core.precomposeunicode", "false"]);
    watched.fence();
    repo.write("cafe\u{301}/b", "x\n");
    watched.hears("a folder that is another one to this repo");
}

#[test]
fn a_tracked_file_in_an_ignored_folder_notifies() {
    let repo = ignoring("out/\n");
    repo.write("out/kept", "x\n");
    repo.git(&["add", "-f", "out/kept"]);
    let watched = Watched::new(repo.path());
    repo.write("out/other", "x\n");
    watched.is_silent("an ignored file");
    repo.write("out/kept", "y\n");
    watched.hears("a tracked file");
}

#[test]
fn an_ignored_odd_document_notifies_in_both_checkouts() {
    let repo = ignoring("odd/\ntarget/\n");
    let worktree = repo.worktree("wt");
    for root in [repo.path(), &worktree] {
        fs::create_dir_all(root.join("odd")).expect("mkdir");
        fs::write(root.join("odd/plan.md"), "one\n").expect("write");
    }
    let watched = Watched::new(&worktree);
    for root in [repo.path(), &worktree] {
        fs::write(root.join("odd/plan.md"), "two\n").expect("write");
        watched.hears("a document");
        watched.settle();
    }
    repo.write("a.ts", "two\n");
    repo.git(&["add", "-A"]);
    watched.is_silent("the main checkout's own work");
}

#[test]
fn a_build_inside_a_document_folder_is_silent_only_where_git_ignores_it() {
    let repo = ignoring("node_modules/\ndocs/.site/\nodd/\n.DS_Store\n");
    let worktree = repo.worktree("wt");
    for reviewed in [repo.path(), &worktree] {
        let watched = Watched::new(reviewed);
        for root in [repo.path(), &worktree] {
            // The main checkout never looks at the worktree.
            if reviewed == repo.path() && root != reviewed {
                continue;
            }
            let write = |path: &str| {
                let path = root.join(path);
                fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
                fs::write(path, format!("{reviewed:?}\n")).expect("write");
            };
            write("docs/guide.md");
            write("odd/tasks/plan.md");
            watched.hears("the documents");
            watched.settle();
            for i in 0..50 {
                write(&format!("docs/node_modules/a/{i}.js"));
                write(&format!("docs/.site/{i}.html"));
                write(&format!("odd/tasks/.cache/{i}"));
            }
            write("docs/.DS_Store");
            watched.is_silent("a build inside the documents");
            write("docs/.shown/a.html");
            watched.hears("a hidden folder that is not ignored");
            watched.settle();
            for document in ["odd/tasks/plan.md", "odd/.hidden.md"] {
                write(document);
                watched.hears("an ignored document");
                watched.settle();
            }
        }
    }
}

#[test]
fn odd_created_after_the_watch_began_notifies() {
    let repo = ignoring("odd/\n");
    let worktree = repo.worktree("wt");
    let watched = Watched::new(&worktree);
    for root in [repo.path(), &worktree] {
        fs::create_dir_all(root.join("odd/tasks")).expect("mkdir");
        fs::write(root.join("odd/tasks/plan.md"), "one\n").expect("write");
        watched.hears("a new document folder");
        watched.settle();
    }
}

#[test]
fn reading_changes_does_not_notify() {
    let repo = ignoring("target/\n");
    let worktree = repo.worktree("wt");
    for root in [repo.path(), &worktree] {
        fs::write(root.join("a.ts"), "two\n").expect("write");
        fs::write(root.join("new.ts"), "new\n").expect("write");
        fs::write(root.join("lost.ts"), "lost\n").expect("write");
        git_in(root, &["add", "lost.ts"]);
        git_in(root, &["commit", "-q", "-m", "lost"]);
        git_in(root, &["rm", "-q", "--cached", "lost.ts"]);
        let watched = Watched::new(root);
        for _ in 0..3 {
            let list = kyra_desktop_lib::review::changes::changes(&git(), root).expect("changes");
            assert!(list.files.len() >= 2, "{:?}", list.files);
            for file in &list.files {
                file_view(&git(), root, &list.base.commit, &file.path, None).expect("view");
            }
        }
        watched.is_silent("a reading");
    }
}

#[test]
fn a_reset_while_a_notification_is_being_handled_is_told_after_it() {
    let repo = ignoring("target/\n");
    let root = repo.path();
    let (tx, calls) = channel();
    let (resume, gate) = channel::<()>();
    let seen = repo_at(root).expect("a checkout");
    let watcher = ReviewWatcher::start(git(), &seen, move || {
        let _ = tx.send(());
        let _ = gate.recv();
    })
    .expect("watch");
    repo.write("a.ts", "two\n");
    calls.recv_timeout(HEARD).expect("an edit");
    repo.git(&["add", "-A"]);
    // Longer than any wait of the watcher: its moment to tell passes while it cannot.
    sleep(Duration::from_millis(2500));
    assert!(calls.try_recv().is_err(), "two at a time");
    resume.send(()).expect("resume");
    calls.recv_timeout(HEARD).expect("the reset was missed");
    drop(resume);
    drop(watcher);
}

#[test]
fn a_notification_that_panics_does_not_end_the_watch() {
    let repo = ignoring("target/\n");
    let seen = repo_at(repo.path()).expect("a checkout");
    let (tx, calls) = channel();
    let _watcher = ReviewWatcher::start(git(), &seen, move || {
        tx.send(()).expect("send");
        panic!("on purpose");
    })
    .expect("watch");
    for text in ["two\n", "three\n"] {
        while calls.recv_timeout(Duration::from_millis(700)).is_ok() {}
        repo.write("a.ts", text);
        assert!(calls.recv_timeout(HEARD).is_ok(), "{text:?} was missed");
    }
}

#[test]
fn a_git_that_cannot_answer_still_notifies() {
    let repo = ignoring("target/\n");
    let tmp = tempfile::tempdir().expect("tempdir");
    for body in ["exit 128", "exec sleep 30"] {
        let watched = Watched::with(fake_git(tmp.path(), body), repo.path());
        repo.write("target/a", body);
        // Past the limit of a question that gets no answer.
        let heard = watched.calls.recv_timeout(Duration::from_secs(10));
        assert!(heard.is_ok(), "lost with {body:?}");
    }
}

#[test]
fn work_inside_a_submodule_is_silent_and_its_commits_are_not() {
    let source = ignoring("target/\n");
    let repo = ignoring("target/\n");
    let from = source.path().to_str().expect("utf-8");
    let allow = ["-c", "protocol.file.allow=always"];
    repo.git(&[&allow[..], &["submodule", "add", "-q", from, "sub"]].concat());
    repo.commit("submodule");
    let sub = repo.path().join("sub");
    let watched = Watched::new(repo.path());
    fs::write(sub.join("a.ts"), "two\n").expect("write");
    repo.write("target/a", "x\n");
    watched.is_silent("work inside a submodule");
    let name = ["-c", "user.name=K", "-c", "user.email=k@example.invalid"];
    git_in(
        &sub,
        &[&name[..], &["commit", "-q", "-a", "-m", "m"]].concat(),
    );
    watched.hears("a commit in a submodule");
}

#[test]
fn commits_in_a_submodule_or_a_branch_called_logs_are_told() {
    let source = ignoring("target/\n");
    let repo = ignoring("target/\n");
    let from = source.path().to_str().expect("utf-8");
    let add = ["-c", "protocol.file.allow=always", "submodule", "add", "-q"];
    for name in ["vendor/logs", "plain"] {
        repo.git(&[&add[..], &[from, name]].concat());
    }
    git_in(
        &repo.path().join("plain"),
        &["checkout", "-q", "-b", "logs/x"],
    );
    repo.commit("submodules");
    let watched = Watched::new(repo.path());
    let name = ["-c", "user.name=K", "-c", "user.email=k@example.invalid"];
    for sub in ["vendor/logs", "plain"] {
        let commit = ["commit", "-q", "--allow-empty", "-m", "m"];
        git_in(&repo.path().join(sub), &[&name[..], &commit].concat());
        watched.hears(sub);
        watched.settle();
    }
}

// Only on a Mac does a name take two questions, which is what leaves one to be asked after the stop.
#[cfg(target_os = "macos")]
#[test]
fn stopping_it_asks_git_nothing_more() {
    let repo = ignoring("target/\n");
    let tmp = tempfile::tempdir().expect("tempdir");
    let log = tmp.path().join("runs");
    let body = format!(
        "case \"$*\" in *' config '*) echo config >> '{0}'; sleep 2;; *) echo other >> '{0}'; sleep 2;; esac",
        log.display()
    );
    let seen = repo_at(repo.path()).expect("a checkout");
    let watcher = ReviewWatcher::start(fake_git(tmp.path(), &body), &seen, || {}).expect("watch");
    let runs = || fs::read_to_string(&log).unwrap_or_default();
    // A name with its accent apart takes two questions: one about the repo, then one about the name.
    wait_for("the first question", || {
        repo.write("cafe\u{301}", "x\n");
        runs().ends_with("config\n")
    });
    let before = runs();
    drop(watcher);
    assert_eq!(runs(), before, "git was asked after the stop");
}

#[test]
fn a_dropped_watcher_is_silent() {
    let repo = ignoring("target/\n");
    let Watched { watcher, calls, .. } = Watched::new(repo.path());
    repo.write("a.ts", "two\n");
    drop(watcher);
    while calls.try_recv().is_ok() {}
    repo.write("a.ts", "three\n");
    // The sender lives in the watcher's thread: its end is the end of that thread.
    let after = calls.recv_timeout(SILENCE);
    assert_eq!(after, Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
}

#[test]
fn dropping_it_while_git_hangs_leaves_no_process_and_no_thread() {
    let repo = ignoring("target/\n");
    let tmp = tempfile::tempdir().expect("tempdir");
    let pid_file = tmp.path().join("pid");
    let body = format!("echo $$ > '{}'\nexec sleep 30", pid_file.display());
    let seen = repo_at(repo.path()).expect("a checkout");
    let alive_while_held = Arc::new(());
    let held = Arc::clone(&alive_while_held);
    let watcher = ReviewWatcher::start(fake_git(tmp.path(), &body), &seen, move || {
        let _ = &held;
    })
    .expect("watch");
    let pid = || {
        fs::read_to_string(&pid_file)
            .ok()?
            .trim()
            .parse::<u32>()
            .ok()
    };
    // The folder's own creation may be told late, so it is written until git is asked.
    wait_for("a question", || {
        repo.write("target/a", "x\n");
        pid().is_some()
    });
    let start = Instant::now();
    drop(watcher);
    assert!(
        start.elapsed() < HEARD,
        "waited for git {:?}",
        start.elapsed()
    );
    assert!(!alive(pid().expect("pid")), "git was left running");
    assert_eq!(Arc::strong_count(&alive_while_held), 1, "a thread is left");
}

fn text(path: &Path) -> &str {
    path.to_str().expect("utf-8 path")
}

#[test]
fn watching_another_checkout_stops_the_first_and_unwatching_stops_it_all() {
    let repo = ignoring("target/\n");
    let other = ignoring("target/\n");
    let state = ReviewState::default();
    let listen = |root: &Path| {
        let (tx, calls) = channel();
        let on_change = move || {
            let _ = tx.send(());
        };
        state.watch(text(root), on_change).expect("watch");
        calls
    };
    // A listener that is gone with its watcher closes the channel: no thread is left to use it.
    let is_over = |calls: Receiver<()>| {
        while calls.try_recv().is_ok() {}
        calls.try_recv() == Err(TryRecvError::Disconnected)
    };
    let first = listen(repo.path());
    let second = listen(other.path());
    assert!(is_over(first), "the first watch goes on");
    other.write("a.ts", "two\n");
    assert!(second.recv_timeout(HEARD).is_ok(), "the second is deaf");
    state.unwatch();
    assert!(is_over(second), "the second watch goes on");
    state.unwatch();
    // One that cannot start does not leave the earlier one running.
    let third = listen(repo.path());
    assert!(state.watch("/nowhere", || {}).is_err());
    assert!(is_over(third), "the third watch goes on");
}

#[test]
fn only_the_top_folder_of_a_checkout_is_reviewed() {
    let repo = ignoring("target/\n");
    repo.write("src/a.ts", "one\n");
    let worktree = repo.worktree("wt");
    let state = ReviewState::default();
    let view = |root: &Path| state.file(text(root), "HEAD", "a.ts", None);
    for root in [repo.path(), &worktree] {
        assert!(state.changes(text(root)).is_ok());
        assert!(view(root).is_ok());
        assert!(state.watch(text(root), || {}).is_ok());
    }
    let outside = tempfile::tempdir().expect("tempdir");
    for root in [&repo.path().join("src"), outside.path(), Path::new("")] {
        let errors = [
            state.changes(text(root)).map(|_| ()),
            view(root).map(|_| ()),
            state.watch(text(root), || {}),
        ];
        for error in errors {
            let error = error.expect_err("another folder was accepted").to_string();
            assert!(
                error.contains("not the top folder of a checkout"),
                "{error}"
            );
        }
    }
}

#[test]
fn each_folder_gets_its_repo_or_nothing_in_order() {
    let repo = ignoring("target/\n");
    repo.write("src/a.ts", "one\n");
    let worktree = repo.worktree("wt");
    let folders = [Path::new("/nowhere"), &repo.path().join("src"), &worktree];
    let found = repos(&folders.map(|folder| text(folder).to_owned()));
    let names: Vec<Option<Option<String>>> = found
        .into_iter()
        .map(|repo| repo.map(|repo| repo.current.name))
        .collect();
    assert_eq!(names, [None, Some(None), Some(Some("wt".into()))]);
}
