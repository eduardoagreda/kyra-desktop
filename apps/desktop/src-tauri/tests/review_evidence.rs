//! The captures and videos the end-to-end tests of a SOL left on disk: where they are found and what they are called.
#![cfg(unix)]

use base64::prelude::{Engine, BASE64_STANDARD};
use kyra_desktop_lib::commands::review::ReviewState;
use kyra_desktop_lib::review::evidence::Run;
use std::fs;
use std::io::{Cursor, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

mod common;
use common::repo::TestRepo;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";

/// A repo, its worktree for SOL-1234, and the folder both are in.
fn project() -> (TestRepo, PathBuf, PathBuf) {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit("base");
    let worktree = repo.worktree("sol-1234-gps");
    let beside = repo.path().canonicalize().expect("real");
    let beside = beside.parent().expect("beside").to_path_buf();
    (repo, worktree, beside)
}

fn put(path: PathBuf, contents: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, contents).expect("write");
}

fn runs(state: &ReviewState, root: &Path) -> Vec<Run> {
    state
        .evidence(root.to_str().expect("utf-8"), None)
        .expect("evidence")
        .runs
}

fn captures(run: &Run) -> Vec<(Option<&str>, Vec<&str>)> {
    run.tests
        .iter()
        .map(|t| {
            (
                t.title.as_deref(),
                t.captures.iter().map(|c| c.name.as_str()).collect(),
            )
        })
        .collect()
}

/// A page as Playwright writes it: `(test, [(name, file)])`.
fn report(tests: &[(&str, &[(&str, &str)])]) -> String {
    let tests: Vec<_> = tests
        .iter()
        .map(|(title, files)| {
            let files: Vec<_> = files
                .iter()
                .map(|(name, file)| serde_json::json!({"name": name, "contentType": "image/png", "path": format!("data/{file}")}))
                .collect();
            serde_json::json!({"title": title, "path": [], "results": [{"attachments": files}]})
        })
        .collect();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("abc.json", options).expect("start");
    zip.write_all(serde_json::json!({ "tests": tests }).to_string().as_bytes())
        .expect("write");
    zip.start_file("report.json", options).expect("start");
    zip.write_all(br#"{"files":[],"stats":{}}"#).expect("write");
    let bytes = zip.finish().expect("finish").into_inner();
    format!(
        "<html><script>window.x = \"data:application/zip;base64,{}\";</script></html>",
        BASE64_STANDARD.encode(bytes)
    )
}

#[test]
fn evidence_is_found_by_sol_number_beside_the_repo_in_the_worktree_and_in_the_main_checkout() {
    let (repo, worktree, beside) = project();
    put(beside.join("overrides/sol-1234-e2e/evidence/qa/a.png"), PNG);
    put(worktree.join("SOL/SOL-1234/evidencias/local/b.png"), PNG);
    repo.write("SOL/SOL-1234/e2e/Evidencia/c.png", PNG);
    // Another SOL, also inside our own worktree, and a folder no SOL names.
    put(beside.join("overrides/sol-999-e2e/evidence/qa/x.png"), PNG);
    put(worktree.join("SOL/SOL-999/evidence/qa/x.png"), PNG);
    put(beside.join("overrides/evidence/qa/x.png"), PNG);
    let state = ReviewState::default();
    let found = runs(&state, &worktree);
    let mut names: Vec<_> = found
        .iter()
        .map(|r| (r.name.as_str(), r.place.as_str()))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [("e2e", "repo"), ("local", "wt"), ("qa", "overrides")]
    );
    // The main checkout is of no SOL.
    assert_eq!(runs(&state, repo.path()), []);
}

#[test]
fn a_run_shows_its_own_captures_then_those_of_the_report_then_those_of_the_results() {
    let (_repo, worktree, beside) = project();
    let evidence = beside.join("overrides/sol-1234-e2e/evidence");
    for run in ["all", "reported"] {
        put(evidence.join(run).join("report/data/f00.png"), PNG);
        put(
            evidence.join(run).join("report/index.html"),
            report(&[("The map shows the trace", &[("01-map", "f00.png")])]),
        );
    }
    put(evidence.join("all/png/01-map.png"), PNG);
    put(evidence.join("all/png/extra.png"), PNG);
    for run in ["all", "reported", "bare"] {
        put(
            evidence
                .join(run)
                .join("results/map-chromium/test-finished-1.png"),
            PNG,
        );
        put(
            evidence.join(run).join("results/map-chromium/video.webm"),
            b"v",
        );
    }
    let found = runs(&ReviewState::default(), &worktree);
    let run = |name: &str| found.iter().find(|r| r.name == name).expect("run");
    assert_eq!(
        captures(run("all")),
        [
            (Some("The map shows the trace"), vec!["01-map"]),
            (None, vec!["extra"])
        ]
    );
    assert!(run("all").tests[0].captures[0]
        .path
        .ends_with("all/png/01-map.png"));
    assert_eq!(
        captures(run("reported")),
        [(Some("The map shows the trace"), vec!["01-map"])]
    );
    assert!(run("reported").tests[0].captures[0]
        .path
        .ends_with("report/data/f00.png"));
    assert_eq!(
        captures(run("bare")),
        [(Some("map-chromium"), vec!["test-finished-1"])]
    );
    // A video only the results have is still listed.
    assert_eq!(run("all").videos[0].test.as_deref(), Some("map-chromium"));
}

#[test]
fn a_report_gives_the_names_and_one_that_cannot_be_read_leaves_the_files() {
    let (_repo, worktree, beside) = project();
    let evidence = beside.join("overrides/sol-1234-e2e/evidence");
    let page = report(&[
        (
            "Second by name, first in the report",
            &[
                ("02-panel", "b.png"),
                ("01-card", "a.png"),
                ("video", "v.webm"),
            ],
        ),
        ("Same picture", &[("again", "a.png")]),
    ]);
    for file in ["a.png", "b.png", "unlisted.png", "v.webm"] {
        put(evidence.join("good/report/data").join(file), PNG);
        put(evidence.join("bad/report/data").join(file), PNG);
    }
    put(evidence.join("good/report/index.html"), page);
    put(
        evidence.join("bad/report/index.html"),
        "data:application/zip;base64,AAAA\"",
    );
    let found = runs(&ReviewState::default(), &worktree);
    let run = |name: &str| found.iter().find(|r| r.name == name);
    assert_eq!(
        captures(run("good").expect("good")),
        [
            (
                Some("Second by name, first in the report"),
                vec!["02-panel", "01-card"]
            ),
            (Some("Same picture"), vec!["again"]),
            (None, vec!["unlisted"]),
        ]
    );
    assert_eq!(
        run("good").unwrap().videos[0].test.as_deref(),
        Some("Second by name, first in the report")
    );
    assert_eq!(
        captures(run("bad").expect("bad")),
        [(None, vec!["a", "b", "unlisted"])]
    );
}

#[test]
fn a_copy_of_a_run_is_shown_once_and_the_latest_run_is_first() {
    let (_repo, worktree, beside) = project();
    let outside = beside.join("overrides/sol-1234-e2e/evidence");
    put(outside.join("old/a.png"), PNG);
    put(outside.join("new/a.png"), PNG);
    put(worktree.join("SOL/SOL-1234/evidence/old/a.png"), PNG);
    let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    for old in [
        outside.join("old/a.png"),
        worktree.join("SOL/SOL-1234/evidence/old/a.png"),
    ] {
        fs::File::options()
            .write(true)
            .open(old)
            .expect("open")
            .set_modified(hour_ago)
            .expect("time");
    }
    let found = runs(&ReviewState::default(), &worktree);
    assert_eq!(
        found.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["new", "old"]
    );
}

#[test]
fn only_what_was_listed_is_read_or_opened_and_never_through_a_link() {
    let (repo, worktree, beside) = project();
    let evidence = beside.join("overrides/sol-1234-e2e/evidence");
    put(evidence.join("qa/a.png"), PNG);
    put(evidence.join("qa/v.webm"), b"v");
    put(evidence.join("qa/run.sh"), b"#!/bin/sh\n");
    put(beside.join("secret/s.png"), PNG);
    put(beside.join("secret/s.webm"), b"v");
    symlink(beside.join("secret/s.png"), evidence.join("qa/link.png")).expect("link");
    symlink(beside.join("secret"), evidence.join("linked")).expect("link");
    let root = worktree.to_str().expect("utf-8");
    let at = |rel: &str| evidence.join(rel).to_str().expect("utf-8").to_owned();
    let state = ReviewState::default();
    assert!(
        state.evidence_image(root, &at("qa/a.png")).is_err(),
        "nothing was listed yet"
    );
    let found = runs(&state, &worktree);
    assert_eq!(found.len(), 1);
    assert_eq!(captures(&found[0]), [(None, vec!["a"])]);
    let image = state.evidence_image(root, &at("qa/a.png")).expect("read");
    assert!(image
        .expect("an image")
        .starts_with("data:image/png;base64,"));
    assert_eq!(
        state
            .evidence_image(root, &at("qa/link.png"))
            .expect("read"),
        None
    );
    assert_eq!(
        state
            .evidence_image(root, &at("linked/s.png"))
            .expect("read"),
        None
    );
    assert!(state
        .evidence_image(root, &at("../../../secret/s.png"))
        .is_err());
    assert!(state
        .evidence_image(root, &beside.join("secret/s.png").to_string_lossy())
        .is_err());
    assert_eq!(
        state.evidence_video(root, &at("qa/v.webm")).expect("video"),
        evidence.join("qa/v.webm")
    );
    for not_one in [
        "qa/a.png",
        "qa/run.sh",
        "linked/s.webm",
        "qa/gone.webm",
        "../../../secret/s.webm",
    ] {
        assert!(
            state.evidence_video(root, &at(not_one)).is_err(),
            "{not_one}"
        );
    }
    // What one checkout listed is not for another.
    assert!(state
        .evidence_image(repo.path().to_str().expect("utf-8"), &at("qa/a.png"))
        .is_err());
}
