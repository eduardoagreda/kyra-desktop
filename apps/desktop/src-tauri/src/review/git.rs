//! Runs the installed `git` the way a bystander must: no optional locks, no pager, no external diff tools,
//! no prompts, and a limit on its time and its output. Errors name the subcommand, the exit code and a cause from a
//! fixed list, never git's output.

use anyhow::{anyhow, bail, Context, Result};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Where git lives, in order of preference. On a Mac: Homebrew (Apple silicon, Intel), then the system's. Elsewhere:
/// one built by hand, the system's, and NixOS's.
const CANDIDATES: [&str; 3] = if cfg!(target_os = "macos") {
    ["/opt/homebrew/bin/git", "/usr/local/bin/git", SYSTEM_GIT]
} else {
    [
        "/usr/local/bin/git",
        SYSTEM_GIT,
        "/run/current-system/sw/bin/git",
    ]
};
/// Present on every Mac, where without the developer tools it is a placeholder that opens Apple's install dialog.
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
const CAUSES: [(&str, &str); 11] = [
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
    ("unable to read files to diff", "a file could not be read"),
    // An object, by its id.
    (
        "fatal: unable to read ",
        "part of the history is not on this computer",
    ),
];

/// A path is only itself: no `*`, no `:(top)` magic. `check-ignore` refuses it.
const LITERAL: &str = "--literal-pathspecs";

/// Placed before every subcommand.
const GLOBAL_ARGS: [&str; 17] = [
    "--no-optional-locks",
    "--no-pager",
    LITERAL,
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
        if !cfg!(target_os = "macos") {
            return Git::locate_in(candidates, env::var_os("PATH"));
        }
        Git::locate_among(&candidates, Path::new(SYSTEM_GIT), Path::new(XCODE_SELECT))
    }

    /// The first of `candidates`, or else of the folders in `path`, as Nix and Linuxbrew leave it.
    fn locate_in(candidates: Vec<PathBuf>, path: Option<OsString>) -> Result<Git> {
        let path = path.unwrap_or_default();
        // A relative folder would make what runs depend on where Kyra was started.
        let folders = env::split_paths(&path).filter(|folder| folder.is_absolute());
        let bin = candidates
            .into_iter()
            .chain(folders.map(|folder| folder.join("git")))
            .find(|bin| is_executable(bin))
            .context("git is not installed")?;
        Ok(Git::new(bin, TIMEOUT))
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

    pub(super) fn timeout(&self) -> Duration {
        self.timeout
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
        self.read_all(dir, args, &[], stdin, ok)
    }

    /// `run` with `paths` after the arguments, as the exact bytes git printed.
    pub(super) fn run_on(&self, dir: &Path, args: &[&str], paths: &[&[u8]]) -> Result<Vec<u8>> {
        self.read_all(dir, args, paths, &[], &[0])
    }

    fn read_all(
        &self,
        dir: &Path,
        args: &[&str],
        paths: &[&[u8]],
        stdin: &[u8],
        ok: &[i32],
    ) -> Result<Vec<u8>> {
        let head = self.read(dir, args, paths, stdin, ok, OUTPUT_LIMIT)?;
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
        self.read(dir, args, &[], &[], &[0], limit)
    }

    fn read(
        &self,
        dir: &Path,
        args: &[&str],
        paths: &[&[u8]],
        stdin: &[u8],
        ok: &[i32],
        limit: usize,
    ) -> Result<Head> {
        let (at, sub) = subcommand(args);
        let mut command = Command::new(&self.bin);
        let (before, after) = args.split_at((at + 1).min(args.len()));
        let global = GLOBAL_ARGS
            .iter()
            .filter(|arg| sub != "check-ignore" || **arg != LITERAL);
        command.args(global).args(before);
        if DIFFING.contains(&sub) {
            command.args(["--no-ext-diff", "--no-textconv"]);
        }
        command
            .args(after)
            .args(paths.iter().map(|path| OsStr::from_bytes(path)))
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
        let what = format!("git {sub}");
        let mut run = capture(&mut command, &what, stdin, limit, self.timeout)?;
        // A file that gets shorter while git reads it can kill git. One that was stopped here is no such case.
        if !run.stdout.cut && run.status.code().is_none() {
            run = capture(&mut command, &what, stdin, limit, self.timeout)?;
        }
        // Stopped at the limit: how it ended says nothing.
        if run.stdout.cut {
            return Ok(run.stdout);
        }
        match run.status.code() {
            Some(code) if ok.contains(&code) => Ok(run.stdout),
            Some(code) => {
                let cause = cause(run.stderr()).map_or(String::new(), |cause| format!(": {cause}"));
                Err(Failed(format!("git {sub} exited with code {code}{cause}")).into())
            }
            None => bail!("git {sub} was killed by a signal"),
        }
    }
}

/// Git ran, and answered that it could not do what it was asked. Any other error is about running it.
#[derive(Debug)]
pub(super) struct Failed(String);

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failed {}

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
    errors: Tail,
}

impl Run {
    /// The end of what it printed on stderr. Everyone who could hold that pipe is gone, unless one left the group:
    /// it is not waited for long.
    fn stderr(&mut self) -> &[u8] {
        let deadline = Instant::now() + Duration::from_millis(200);
        while self.errors.pipe.is_some() && Instant::now() < deadline {
            let _ = wait_for_any(
                &[(self.errors.fd(), libc::POLLIN)],
                Duration::from_millis(10),
            );
            self.errors.read();
        }
        &self.errors.bytes
    }
}

/// Reads a pipe so its writer never stalls, and keeps the last `STDERR_TAIL` bytes.
struct Tail {
    /// `None` once it ended.
    pipe: Option<ChildStderr>,
    bytes: Vec<u8>,
}

impl Tail {
    fn fd(&self) -> RawFd {
        self.pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd)
    }

    /// Takes what is there now, at most one chunk.
    fn read(&mut self) {
        if read_some(&mut self.pipe, &mut self.bytes).is_err() {
            self.pipe = None;
        }
        let extra = self.bytes.len().saturating_sub(STDERR_TAIL);
        self.bytes.drain(..extra);
    }
}

/// Runs `command` in a process group of its own, for at most `timeout` and reading at most `limit` bytes of its
/// output. Whatever happens, nothing of the group is left, nor a thread or a pipe of this process.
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
    let mut input = child.stdin.take();
    let mut output = child.stdout.take();
    let mut errors = Tail {
        pipe: child.stderr.take(),
        bytes: Vec::new(),
    };
    let mut head = Vec::new();
    // All three pipes are served while the child runs, so none can fill up and stall it.
    let mut serve = || -> io::Result<bool> {
        let mut unsent = stdin;
        for fd in [fd_of(&input), fd_of(&output), errors.fd()] {
            never_block(fd)?;
        }
        loop {
            if unsent.is_empty() {
                input = None;
            }
            if head.len() > limit || (output.is_none() && has_exited(child.id())?) {
                return Ok(true);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // It still runs, or it exited and a helper holds its output.
                return Ok(false);
            }
            // With its output closed only its exit is missing, and no pipe tells that.
            let pause = if output.is_some() {
                left
            } else {
                left.min(Duration::from_millis(1))
            };
            let pipes = [
                (fd_of(&input), libc::POLLOUT),
                (fd_of(&output), libc::POLLIN),
                (errors.fd(), libc::POLLIN),
            ];
            let [writable, readable, failing] = wait_for_any(&pipes, pause)?;
            if let (true, Some(pipe)) = (writable, &mut input) {
                match pipe.write(unsent) {
                    Ok(sent) => unsent = &unsent[sent..],
                    Err(error) if is_not_ready(&error) => {}
                    // The child may exit without reading everything; that is its answer, not an error.
                    Err(_) => unsent = &[],
                }
            }
            if readable {
                read_some(&mut output, &mut head)?;
            }
            if failing {
                errors.read();
            }
        }
    };
    let ended = serve();
    // SAFETY: the child leads this group (`process_group(0)`) and has not been collected (`has_exited` only
    // looks), so its pid still names the group and nothing else. An empty group is a harmless error.
    unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
    let status = child.wait();
    if !ended.with_context(|| format!("could not read {what}"))? {
        bail!("{what} timed out after {} ms", timeout.as_millis());
    }
    let cut = head.len() > limit;
    head.truncate(limit);
    Ok(Run {
        stdout: Head { bytes: head, cut },
        status: status.with_context(|| format!("could not wait for {what}"))?,
        errors,
    })
}

fn fd_of(pipe: &Option<impl AsRawFd>) -> RawFd {
    pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd)
}

/// Adds to `bytes` what `pipe` has now, at most one chunk; a pipe that ended becomes `None`.
fn read_some(pipe: &mut Option<impl Read>, bytes: &mut Vec<u8>) -> io::Result<()> {
    let mut chunk = [0; 64 * 1024];
    match pipe.as_mut().map(|pipe| pipe.read(&mut chunk)) {
        Some(Ok(0)) => *pipe = None,
        Some(Ok(read)) => bytes.extend_from_slice(&chunk[..read]),
        Some(Err(error)) if !is_not_ready(&error) => return Err(error),
        _ => {}
    }
    Ok(())
}

fn is_not_ready(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

fn never_block(fd: RawFd) -> io::Result<()> {
    // SAFETY: both calls only read and set the flags of a descriptor this process owns.
    let set = unsafe {
        libc::fcntl(
            fd,
            libc::F_SETFL,
            libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK,
        )
    };
    if set == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Which of `pipes` (a descriptor, or -1 for none, and what it is waited for) have something to tell, after `pause` at
/// most.
fn wait_for_any<const N: usize>(
    pipes: &[(RawFd, libc::c_short); N],
    pause: Duration,
) -> io::Result<[bool; N]> {
    let mut polled = pipes.map(|(fd, events)| libc::pollfd {
        fd,
        events,
        revents: 0,
    });
    // Rounded up, or the last millisecond would be spent in a loop.
    let pause = libc::c_int::try_from(pause.as_millis() + 1).unwrap_or(libc::c_int::MAX);
    // SAFETY: `polled` is an array of N valid entries that outlives the call; a negative descriptor is skipped.
    if unsafe { libc::poll(polled.as_mut_ptr(), N as libc::nfds_t, pause) } == -1 {
        let error = io::Error::last_os_error();
        if !is_not_ready(&error) {
            return Err(error);
        }
    }
    Ok(polled.map(|entry| entry.revents != 0))
}

/// Has the child `pid` exited? It is not collected.
fn has_exited(pid: u32) -> io::Result<bool> {
    // SAFETY: an all-zero `siginfo_t` is a valid value, and the call only writes to it.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` outlives the call and `pid` is a child of this process that nobody has collected.
    if unsafe { libc::waitid(libc::P_PID, pid, &mut info, options) } != 0 {
        let error = io::Error::last_os_error();
        return if is_not_ready(&error) {
            Ok(false)
        } else {
            Err(error)
        };
    }
    // SAFETY: `waitid` filled `info` for a child, or left it all zero.
    Ok(unsafe { info.si_pid() } != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_is_found_in_the_absolute_folders_of_path_after_the_usual_places() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let git_in = |name: &str| {
            let folder = tmp.path().join(name);
            fs::create_dir(&folder).expect("mkdir");
            let bin = folder.join("git");
            fs::write(&bin, "").expect("write");
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
            bin
        };
        let (usual, nix) = (git_in("usual"), git_in("nix"));
        let missing = tmp.path().join("none/git");
        let path = env::join_paths([Path::new("."), nix.parent().unwrap()]).expect("path");

        let found = |candidates: &[&PathBuf], path: Option<OsString>| {
            let candidates = candidates.iter().map(|bin| (*bin).clone()).collect();
            Git::locate_in(candidates, path).map(|git| git.bin)
        };
        assert_eq!(
            found(&[&missing, &usual], Some(path.clone())).unwrap(),
            usual
        );
        assert_eq!(found(&[&missing], Some(path)).unwrap(), nix);
        assert!(found(&[&missing], None).is_err());
        // `cargo test` runs in the crate's folder, so `.` is a real one.
        assert!(found(&[], Some(OsString::from("."))).is_err());
    }
}
