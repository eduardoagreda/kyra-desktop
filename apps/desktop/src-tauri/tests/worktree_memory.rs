//! The worktree memory file: a private JSON next to the preferences, never overwritten after a failed read.

use kyra_desktop_lib::worktree_memory::{load, save, By, Choice, WorktreeMemory, FILE};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn sample() -> WorktreeMemory {
    let mut memory = WorktreeMemory::default();
    memory
        .known
        .insert("/r/kyra".into(), vec!["/r/kyra".into(), "/w/t12".into()]);
    memory.choices.entry("lane-1".into()).or_default().insert(
        "/r/kyra".into(),
        Choice {
            root: "/w/t12".into(),
            by: By::Kyra,
        },
    );
    memory
}

#[test]
fn a_missing_or_damaged_memory_file_gives_an_empty_memory() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        load(dir.path()).expect("missing"),
        WorktreeMemory::default()
    );
    for body in ["{not json", "[]", r#"{"choices":{"l":{"r":{"root":1}}}}"#] {
        fs::write(dir.path().join(FILE), body).expect("seed");
        assert_eq!(load(dir.path()).expect(body), WorktreeMemory::default());
    }
}

#[test]
fn the_memory_is_saved_in_the_agreed_json() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("cfg");
    save(&config, &sample()).expect("save");
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(config.join(FILE)).expect("read")).expect("json");
    assert_eq!(
        json,
        serde_json::json!({
            "known": { "/r/kyra": ["/r/kyra", "/w/t12"] },
            "choices": { "lane-1": { "/r/kyra": { "root": "/w/t12", "by": "kyra" } } }
        })
    );
    assert_eq!(load(&config).expect("load"), sample());
    let author = r#"{"choices":{"l":{"/r":{"root":"/r","by":"author"}}}}"#;
    fs::write(config.join(FILE), author).expect("seed");
    assert_eq!(
        load(&config).expect("load").choices["l"]["/r"].by,
        By::Author
    );
}

#[cfg(unix)]
#[test]
fn the_memory_and_its_folder_are_owner_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("cfg");
    save(&config, &sample()).expect("save");
    let mode = |p: &std::path::Path| fs::metadata(p).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode(&config.join(FILE)), 0o600);
    assert_eq!(mode(&config), 0o700);
}

#[test]
fn a_read_error_that_is_not_missing_is_an_error_and_leaves_the_file_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    // A folder where the file should be cannot be read as a file.
    fs::create_dir(dir.path().join(FILE)).expect("seed");
    assert!(load(dir.path()).is_err());
    assert!(dir.path().join(FILE).is_dir(), "nothing replaced it");
}

#[test]
fn a_damaged_memory_file_is_kept_aside() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join(FILE), "{not json").expect("seed");
    load(dir.path()).expect("load");
    save(dir.path(), &sample()).expect("save");
    let kept = dir.path().join("worktrees.damaged.json");
    assert_eq!(fs::read_to_string(kept).expect("kept"), "{not json");
    assert_eq!(load(dir.path()).expect("load"), sample());
}

#[test]
fn what_a_lane_reviews_in_another_repo_and_what_was_dismissed_are_kept() {
    let dir = tempfile::tempdir().expect("tempdir");
    let json = r#"{"known":{},"choices":{},
        "away":{"l":{"home":"/r","mainRoot":"/s","root":"/s-wt"}},
        "dismissed":{"l":{"/s-wt":"main 1234"}}}"#;
    fs::write(dir.path().join(FILE), json).expect("seed");
    let memory = load(dir.path()).expect("load");
    assert_eq!(memory.away["l"].root, "/s-wt");
    save(dir.path(), &memory).expect("save");
    let saved = fs::read(dir.path().join(FILE)).expect("read");
    let saved: serde_json::Value = serde_json::from_slice(&saved).expect("json");
    assert_eq!(
        saved,
        serde_json::from_str::<serde_json::Value>(json).unwrap()
    );
}
