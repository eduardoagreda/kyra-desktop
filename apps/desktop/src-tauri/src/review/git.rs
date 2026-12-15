//! Runs the installed `git` the way a bystander must: no optional locks, no pager, no external diff tools,
//! no prompts, and a limit on its time and its output. Errors name the subcommand, the exit code and a cause from a
//! fixed list, never git's output.

use anyhow::{anyhow, bail, Context, Result};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Where git lives on a Mac, in order of preference: Homebrew (Apple silicon, Intel), then the system's.
const CANDIDATES: [&str; 3] = ["/opt/homebrew/bin/git", "/usr/local/bin/git", SYSTEM_GIT];
/// Present on every Mac. Without the developer tools it is a placeholder that opens Apple's install dialog.
const SYSTEM_GIT: &str = "/usr/bin/git";
/// `-p` prints the folder of the developer tools, and never opens the dialog.
const XCODE_SELECT: &str = "/usr/bin/xcode-select";
const TIMEOUT: Duration = Duration::from_secs(10);
/// The most a run may print: the list of some 300,000 changed files. More is an error, or a cut in `run_head`.
pub const OUTPUT_LIMIT: usize = 64 * 1024 * 1024;
/// How much of the end of stderr is kept to find the cause of a failure.
const STDERR_TAIL: usize = 8 * 1024;
/// Where git's helpers (git-lfs, credential tools) live when the app was not started from a shell: Homebrew and
/// MacPorts.
const TOOL_DIRS: [&str; 3] = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"];
/// The same for Nix. These and the ones under the home folder come last, to find only what is nowhere else: a
/// version manager's stand-in for a program fails when no version is chosen.
const NIX_DIRS: [&str; 2] = [
    "/run/current-system/sw/bin",
    "/nix/var/nix/profiles/default/bin",
];
/// Under the home folder: Nix, mise and asdf.
const HOME_TOOL_DIRS: [&str; 3] = [".nix-profile/bin", ".local/share/mise/shims", ".asdf/shims"];
/// Every subcommand that can print a diff, and so start a program the config or the attributes name.
const DIFFING: [&str; 6] = [
    "diff",
    "diff-files",
    "diff-index",
    "diff-tree",
    "log",
    "show",
];
/// What git says on a line of its own when it fails, and how it is told. Its text stays here: it can hold content.
const CAUSES: [(&str, &str); 9] = [
    (
        "not a git repository",
        "this folder is not in a git repository",
    ),
    (
        "detected dubious ownership",
        "git does not trust this repository because another user owns it",
    ),
    ("clean filter '", "a required filter failed or is missing"),
    ("index.lock'", "the index is locked"),
    ("index file corrupt", "the index is damaged"),
    ("index file smaller than expected", "the index is damaged"),
    ("unable to map index file", "the index is damaged"),
    (
        "from promisor remote",
        "part of the history is not on this computer",
    ),
    ("error: open(\"", "a file could not be read"),
];

/// Placed before every subcommand.
const GLOBAL_ARGS: [&str; 17] = [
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
    // By name. A configured order would move a file's patch away from the start, and one that is missing fails.
    "-c",
    "diff.orderFile=/dev/null",
    // Git's own defaults: how close two changes have to be to print as one, and where a block that fits in more than
    // one place is drawn.
    "-c",
    "diff.interHunkContext=0",
    "-c",
    "diff.indentHeuristic=true",
];

/// Goes before the subcommand when an argument is a name git printed. On a Mac git recomposes the accents of its
/// arguments, and a name stored with them apart would no longer match itself.
pub const EXACT_NAMES: [&str; 2] = ["-c", "core.precomposeunicode=false"];

/// Variables that would send git to another repository, change its config or change what a diff prints.
const REDIRECTING: [&str; 16] = [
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
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_SHALLOW_FILE",
    "GIT_GRAFT_FILE",
];
/// The numbered variables that go with `GIT_CONFIG_COUNT`.
const REDIRECTING_PREFIXES: [&str; 2] = ["GIT_CONFIG_KEY_", "GIT_CONFIG_VALUE_"];

#[derive(Debug, Clone)]
pub struct Git {
    bin: PathBuf,
    timeout: Duration,
    /// Read instead of the repository's own index.
    index: Option<PathBuf>,
}

/// The beginning of what a run printed.
#[derive(Debug)]
pub struct Head {
    pub bytes: Vec<u8>,
    /// There was more.
    pub cut: bool,
}

impl Git {
    /// The first usable git among the usual places, with a 10 s limit per run.
    pub fn locate() -> Result<Git> {
        let candidates: Vec<PathBuf> = CANDIDATES.iter().map(PathBuf::from).collect();
        Git::locate_among(&candidates, Path::new(SYSTEM_GIT), Path::new(XCODE_SELECT))
    }

    /// `locate` over a given list, in order. `system` only counts when `xcode_select` knows where the real one is.
    pub fn locate_among(candidates: &[PathBuf], system: &Path, xcode_select: &Path) -> Result<Git> {
        let mut unknown = None;
        for bin in candidates.iter().filter(|path| is_executable(path)) {
            let usable = *bin != *system
                || has_developer_git(xcode_select).unwrap_or_else(|error| {
                    unknown = Some(error);
                    false
                });
            if usable {
                return Ok(Git::new(bin.clone(), TIMEOUT));
            }
        }
        Err(unknown.map_or_else(
            || anyhow!("git is not installed"),
            |error| error.context("could not check if the developer tools are installed"),
        ))
    }

    pub fn new(bin: PathBuf, timeout: Duration) -> Git {
        Git {
            bin,
            timeout,
            index: None,
        }
    }

    /// The same git, reading the index in `file`.
    pub(super) fn with_index(&self, file: &Path) -> Git {
        Git {
            index: Some(file.to_path_buf()),
            ..self.clone()
        }
    }

    pub fn bin(&self) -> &Path {
        &self.bin
    }

    /// The `PATH` for git: its own folder, Homebrew and MacPorts, the inherited one, then Nix and the version managers.
    /// Only the folders that exist are added.
    fn path(&self) -> OsString {
        let own = self.bin.parent().map(Path::to_path_buf);
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let under_home = home
            .iter()
            .flat_map(|home| HOME_TOOL_DIRS.iter().map(move |dir| home.join(dir)));
        let tools = TOOL_DIRS.iter().map(PathBuf::from);
        let fallbacks = NIX_DIRS.iter().map(PathBuf::from).chain(under_home);
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs: Vec<PathBuf> = Vec::new();
        for dir in own
            .into_iter()
            .chain(tools.filter(|dir| dir.is_dir()))
            .chain(std::env::split_paths(&inherited))
            .chain(fallbacks.filter(|dir| dir.is_dir()))
        {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        std::env::join_paths(dirs).unwrap_or(inherited)
    }

    /// stdout of a successful run in `dir`; the error names the subcommand, exit code and cause, never output.
    pub fn run(&self, dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
        self.run_with(dir, args, &[], &[0])
    }

    /// `run` with stdin, accepting the listed exit codes as success.
    pub fn run_with(&self, dir: &Path, args: &[&str], stdin: &[u8], ok: &[i32]) -> Result<Vec<u8>> {
        let head = self.read(dir, args, stdin, ok, OUTPUT_LIMIT)?;
        if head.cut {
            bail!(
                "the output of git {} is too large: more than {} MiB",
                subcommand(args).1,
                OUTPUT_LIMIT / (1024 * 1024)
            );
        }
        Ok(head.bytes)
    }

    /// `run` for a caller that only needs the beginning: past `limit` bytes git is stopped and the rest is left out.
    pub fn run_head(&self, dir: &Path, args: &[&str], limit: usize) -> Result<Head> {
        self.read(dir, args, &[], &[0], limit)
    }

    fn read(
        &self,
        dir: &Path,
        args: &[&str],
        stdin: &[u8],
        ok: &[i32],
        limit: usize,
    ) -> Result<Head> {
        let (at, sub) = subcommand(args);
        let mut command = Command::new(&self.bin);
        let (before, after) = args.split_at((at + 1).min(args.len()));
        command.args(GLOBAL_ARGS).args(before);
        if DIFFING.contains(&sub) {
            command.args(["--no-ext-diff", "--no-textconv"]);
        }
        command
            .args(after)
            .current_dir(dir)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            // A clone without its whole history would download what it lacks, and write it in the repo.
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("LC_ALL", "C")
            .env("PATH", self.path());
        for name in REDIRECTING {
            command.env_remove(name);
        }
        for (name, _) in std::env::vars_os() {
            let text = name.to_string_lossy();
            if REDIRECTING_PREFIXES.iter().any(|p| text.starts_with(p)) {
                command.env_remove(&name);
            }
        }
        if let Some(index) = &self.index {
            command.env("GIT_INDEX_FILE", index);
        }
        let run = capture(
            &mut command,
            &format!("git {sub}"),
            stdin,
            limit,
            self.timeout,
        )?;
        // Stopped at the limit: how it ended says nothing.
        if run.stdout.cut {
            return Ok(run.stdout);
        }
        let cause = || cause(&run.stderr).map_or(String::new(), |cause| format!(": {cause}"));
        match run.status.code() {
            Some(code) if ok.contains(&code) => Ok(run.stdout),
            Some(code) => bail!("git {sub} exited with code {code}{}", cause()),
            None => bail!("git {sub} was killed by a signal"),
        }
    }
}

/// The subcommand in `args` and where it is, after any `-c <setting>`.
fn subcommand<'a>(args: &[&'a str]) -> (usize, &'a str) {
    let mut at = 0;
    while args.get(at) == Some(&"-c") {
        at += 2;
    }
    (at, args.get(at).copied().unwrap_or("(none)"))
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Are the developer tools there, git included? The folder `xcode-select` names may be gone. An error when it gives no
/// answer.
fn has_developer_git(xcode_select: &Path) -> Result<bool> {
    let mut command = Command::new(xcode_select);
    let run = capture(command.arg("-p"), "xcode-select", &[], 4096, TIMEOUT)?;
    if run.status.code().is_none() {
        bail!("xcode-select was killed by a signal");
    }
    let folder = String::from_utf8_lossy(&run.stdout.bytes).trim().to_owned();
    Ok(run.status.success() && is_executable(&Path::new(&folder).join("usr/bin/git")))
}

/// The cause in what git printed, if it is a known one.
fn cause(stderr: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(stderr);
    // A filter writes to the same place: only git's own lines count.
    let said: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("fatal: ") || line.starts_with("error: "))
        .collect();
    CAUSES
        .iter()
        .find(|(sign, _)| said.iter().any(|line| line.contains(sign)))
        .map(|(_, cause)| *cause)
}

struct Run {
    stdout: Head,
    status: ExitStatus,
    /// Its last `STDERR_TAIL` bytes.
    stderr: Vec<u8>,
}

/// Runs `command` in a process group of its own, for at most `timeout` and reading at most `limit` bytes of its
/// output. Whatever happens, nothing of the group is left.
fn capture(
    command: &mut Command,
    what: &str,
    stdin: &[u8],
    limit: usize,
    timeout: Duration,
) -> Result<Run> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .with_context(|| format!("could not start {what}"))?;
    let deadline = Instant::now() + timeout;

    // The pipes are served while the child runs, so a large output or input cannot fill one and stall.
    let mut input = child.stdin.take().expect("piped stdin");
    let payload = stdin.to_vec();
    thread::spawn(move || {
        // The child may exit without reading everything; that is its answer, not an error.
        let _ = input.write_all(&payload);
    });
    let output = child.stdout.take().expect("piped stdout");
    let (sender, stdout) = mpsc::channel();
    thread::spawn(move || sender.send(read_head(output, limit)));
    let errors = child.stderr.take().expect("piped stderr");
    let (sender, stderr) = mpsc::channel();
    thread::spawn(move || sender.send(read_tail(errors)));

    let head = match stdout.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(head)) if head.cut => Ok(Some(head)),
        Ok(Ok(head)) => exits_before(child.id(), deadline).map(|exited| exited.then_some(head)),
        Ok(Err(error)) => Err(error),
        // It still runs, or it exited and a helper holds the pipe.
        Err(_) => Ok(None),
    };
    // SAFETY: the child leads this group (`process_group(0)`) and has not been collected (`exits_before` only
    // looks), so its pid still names the group and nothing else. An empty group is a harmless error.
    unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
    let status = child.wait();
    let stdout = head
        .with_context(|| format!("could not read {what}"))?
        .ok_or_else(|| anyhow!("{what} timed out after {} ms", timeout.as_millis()))?;
    Ok(Run {
        stdout,
        status: status.with_context(|| format!("could not wait for {what}"))?,
        // Everyone who could hold this pipe is gone, unless one left the group: then there is no cause to tell.
        stderr: stderr
            .recv_timeout(Duration::from_millis(200))
            .unwrap_or_default(),
    })
}

fn read_head(output: impl Read, limit: usize) -> io::Result<Head> {
    let mut bytes = Vec::new();
    output.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    let cut = bytes.len() > limit;
    bytes.truncate(limit);
    Ok(Head { bytes, cut })
}

/// Reads to the end so the writer never stalls, and keeps the last `STDERR_TAIL` bytes.
fn read_tail(mut errors: impl Read) -> Vec<u8> {
    let mut tail = Vec::new();
    let mut chunk = [0; STDERR_TAIL];
    while let Ok(read @ 1..) = errors.read(&mut chunk) {
        tail.extend_from_slice(&chunk[..read]);
        tail.drain(..tail.len().saturating_sub(STDERR_TAIL));
    }
    tail
}

/// Waits for the exit of the child `pid` without collecting it; `false` when the deadline comes first.
fn exits_before(pid: u32, deadline: Instant) -> io::Result<bool> {
    loop {
        // SAFETY: an all-zero `siginfo_t` is a valid value, and the call only writes to it.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        // SAFETY: `info` outlives the call and `pid` is a child of this process that nobody has collected.
        if unsafe { libc::waitid(libc::P_PID, pid, &mut info, options) } != 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        } else if info.si_pid != 0 {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(1));
    }
}
