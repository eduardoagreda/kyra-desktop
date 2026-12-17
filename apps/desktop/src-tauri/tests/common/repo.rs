//! A throwaway git repository for the review tests, isolated from the author's git config.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;
use tempfile::TempDir;

/// Variables that would redirect git away from the repository under test, or change its config.
const REDIRECTING: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_SHALLOW_FILE",
    "GIT_GRAFT_FILE",
];

/// Keeps the runner under test, which inherits this process's environment, away from the author's git config and
/// global ignore list.
fn isolate() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_SYSTEM", "/dev/null");
        std::env::set_var("XDG_CONFIG_HOME", "/dev/null");
    });
}

/// `<tmp>/repo` on `main`; its remote (`<tmp>/origin.git`) and worktrees (`<tmp>/wt/<name>`) live beside it.
pub struct TestRepo {
    tmp: TempDir,
    root: PathBuf,
}

impl TestRepo {
    pub fn new() -> Self {
        Self::with_format("sha1")
    }

    /// With the ids of `format`: `sha1` or `sha256`.
    pub fn with_format(format: &str) -> Self {
        isolate();
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("repo");
        std::fs::create_dir(&root).expect("mkdir");
        let repo = TestRepo { tmp, root };
        let format = format!("--object-format={format}");
        repo.git(&["init", "-q", "-b", "main", &format]);
        repo.git(&["config", "user.name", "Kyra Test"]);
        repo.git(&["config", "user.email", "kyra@example.invalid"]);
        repo
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Writes `contents` at `rel`, creating its folders.
    pub fn write(&self, rel: &str, contents: impl AsRef<[u8]>) {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, contents).expect("write");
    }

    /// Stages everything, then commits it.
    pub fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    /// Commits a tree with one line in each of `names`, which need not be UTF-8, and puts it in the index.
    pub fn commit_names(&self, names: &[&[u8]]) {
        self.write(".git/blob", "a\n");
        let blob = self.git(&["hash-object", "-w", ".git/blob"]);
        let mut records = Vec::new();
        for name in names {
            records.extend(format!("100644 blob {blob}\t").bytes());
            records.extend([name, &b"\0"[..]].concat());
        }
        self.write(".git/records", records);
        let mktree = command(&self.root)
            .args(["mktree", "-z"])
            .stdin(std::fs::File::open(self.root.join(".git/records")).expect("open"))
            .output()
            .expect("run git");
        let tree = String::from_utf8(mktree.stdout).expect("utf-8");
        let commit = self.git(&["commit-tree", "-m", "names", tree.trim()]);
        self.git(&["update-ref", "HEAD", &commit]);
        self.git(&["read-tree", "HEAD"]);
    }

    /// Runs git in the repo and returns its trimmed stdout; a failure fails the test.
    pub fn git(&self, args: &[&str]) -> String {
        git_in(&self.root, args)
    }

    /// Adds a bare `origin` holding `main`, so `origin/main` exists.
    pub fn with_origin(self) -> Self {
        let origin = self.tmp.path().join("origin.git");
        let origin = origin.to_str().expect("utf-8 path").to_owned();
        git_in(
            self.tmp.path(),
            &["init", "-q", "--bare", "-b", "main", &origin],
        );
        self.git(&["remote", "add", "origin", &origin]);
        self.git(&["push", "-q", "origin", "main"]);
        self
    }

    /// A linked worktree on a new branch `name`.
    pub fn worktree(&self, name: &str) -> PathBuf {
        let path = self.tmp.path().join("wt").join(name);
        let path_text = path.to_str().expect("utf-8 path").to_owned();
        self.git(&["worktree", "add", "-q", "-b", name, &path_text]);
        path
    }
}

/// A git that sees only `dir`'s repository and its config.
pub fn command(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        // Git tidies up on its own after a commit or a clone, and its lock file comes and goes while a test looks.
        .args(["-c", "maintenance.auto=false"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0");
    for name in REDIRECTING {
        command.env_remove(name);
    }
    command
}

pub fn git_in(dir: &Path, args: &[&str]) -> String {
    let output = command(dir).args(args).output().expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}
