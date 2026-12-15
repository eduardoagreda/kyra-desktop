//! Runs the installed `git` the way a bystander must: no optional locks, no pager, no external tools,
//! no prompts, and a time limit. Errors name the subcommand and exit code, never git's output.

use anyhow::{anyhow, bail, Context, Result};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Where git lives on a Mac, in order of preference: Homebrew (Apple silicon, Intel), then the system's.
const CANDIDATES: [&str; 3] = [
    "/opt/homebrew/bin/git",
    "/usr/local/bin/git",
    "/usr/bin/git",
];
const TIMEOUT: Duration = Duration::from_secs(10);
/// Where git's helpers (git-lfs, credential tools) live when the app was not started from a shell.
const TOOL_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// Placed before every subcommand.
const GLOBAL_ARGS: [&str; 11] = [
    "--no-optional-locks",
    "--no-pager",
    // A path is only itself: no `*`, no `:(top)` magic.
    "--literal-pathspecs",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "color.ui=false",
    // `diff` rewrites a stale index on its own, even with optional locks off; the agent owns that file.
    "-c",
    "diff.autoRefreshIndex=false",
    // Blank context lines print as an empty line instead of a single space, which a reader of the hunks would skip.
    "-c",
    "diff.suppressBlankEmpty=false",
];

/// Goes before the subcommand when an argument is a name git printed. On a Mac git recomposes the accents of its
/// arguments, and a name stored with them apart would no longer match itself.
pub const EXACT_NAMES: [&str; 2] = ["-c", "core.precomposeunicode=false"];

/// Variables that would send git to another repository or change what a diff prints.
const REDIRECTING: [&str; 12] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_EXTERNAL_DIFF",
    "GIT_DIFF_OPTS",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
];

#[derive(Debug, Clone)]
pub struct Git {
    bin: PathBuf,
    timeout: Duration,
}

impl Git {
    /// The first git that exists among the usual places, with a 10 s limit per run.
    pub fn locate() -> Result<Git> {
        let candidates: Vec<PathBuf> = CANDIDATES.iter().map(PathBuf::from).collect();
        Git::locate_among(&candidates)
    }

    /// `locate` over a given list, in order.
    pub fn locate_among(candidates: &[PathBuf]) -> Result<Git> {
        candidates
            .iter()
            .find(|path| path.is_file())
            .map(|bin| Git::new(bin.clone(), TIMEOUT))
            .ok_or_else(|| anyhow!("git is not installed"))
    }

    pub fn new(bin: PathBuf, timeout: Duration) -> Git {
        Git { bin, timeout }
    }

    pub fn bin(&self) -> &Path {
        &self.bin
    }

    /// The `PATH` for git: its own folder first, then the usual tool folders, then the inherited one.
    fn path(&self) -> std::ffi::OsString {
        let own = self.bin.parent().map(Path::to_path_buf);
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs: Vec<PathBuf> = Vec::new();
        for dir in own
            .into_iter()
            .chain(TOOL_DIRS.iter().map(PathBuf::from))
            .chain(std::env::split_paths(&inherited))
        {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        std::env::join_paths(dirs).unwrap_or(inherited)
    }

    /// stdout of a successful run in `dir`; the error names the subcommand and exit code, never output.
    pub fn run(&self, dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
        self.run_with(dir, args, &[], &[0])
    }

    /// `run` with stdin, accepting the listed exit codes as success.
    pub fn run_with(&self, dir: &Path, args: &[&str], stdin: &[u8], ok: &[i32]) -> Result<Vec<u8>> {
        let sub = match args {
            ["-c", _, sub, ..] | [sub, ..] => sub,
            [] => "(none)",
        };
        let mut command = Command::new(&self.bin);
        command
            .args(GLOBAL_ARGS)
            .args(args)
            .current_dir(dir)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .env("PATH", self.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Output never leaves this module, so there is nothing to keep from stderr.
            .stderr(Stdio::null())
            // Its own group: a timeout can take the helpers git started down with it.
            .process_group(0);
        for name in REDIRECTING {
            command.env_remove(name);
        }
        let mut child = command
            .spawn()
            .with_context(|| format!("could not start git {sub}"))?;
        let deadline = Instant::now() + self.timeout;

        // Both pipes are served while the child runs, so a large output or input cannot fill one and stall.
        let mut input = child.stdin.take().expect("piped stdin");
        let payload = stdin.to_vec();
        thread::spawn(move || {
            // The child may exit without reading everything; that is its answer, not an error.
            let _ = input.write_all(&payload);
        });
        let mut output = child.stdout.take().expect("piped stdout");
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = sender.send(output.read_to_end(&mut bytes).map(|_| bytes));
        });

        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(2)),
                Ok(None) => return Err(timed_out(&mut child, sub, self.timeout)),
                Err(error) => {
                    reap(&mut child);
                    return Err(error).with_context(|| format!("could not wait for git {sub}"));
                }
            }
        };
        let bytes = match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(read) => read.with_context(|| format!("could not read git {sub}"))?,
            // A helper outlived git and still holds the pipe.
            Err(_) => return Err(timed_out(&mut child, sub, self.timeout)),
        };
        match status.code() {
            Some(code) if ok.contains(&code) => Ok(bytes),
            Some(code) => bail!("git {sub} exited with code {code}"),
            None => bail!("git {sub} was killed by a signal"),
        }
    }
}

fn timed_out(child: &mut Child, sub: &str, limit: Duration) -> anyhow::Error {
    reap(child);
    anyhow!("git {sub} timed out after {} ms", limit.as_millis())
}

/// Kills the child's whole process group and collects the child.
fn reap(child: &mut Child) {
    // SAFETY: SIGKILL to the group this child leads (`process_group(0)`); the child is not yet collected,
    // so its pid still names that group. It fails harmlessly when the group is already empty.
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    // Already gone is the usual answer; the wait below reaps it either way.
    let _ = child.kill();
    let _ = child.wait();
}
