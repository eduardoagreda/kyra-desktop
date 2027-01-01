//! Adapter over `kyra_os`, which holds every call to the system.

use super::{ChildEnv, PtyWriter};
use crate::place::FolderScanner;
use crate::sessions::agent::{agent_of, is_agent};
use crate::sessions::{front_among, Member};
use anyhow::{bail, Context, Result};
use kyra_os::console::{as_keys, Command, Console};
use kyra_os::processes::{
    command_line, own_folder, phys_footprint, process_name, table_of, ProcessEntry,
};
use kyra_os::stop;
use kyra_protocol::SpawnSpec;
use std::borrow::Cow;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub struct PtyProcess {
    console: Console,
    reaped: AtomicBool,
    began_in: PathBuf,
    /// The last folder the shell's prompt said.
    said: Arc<Mutex<Option<PathBuf>>>,
}

impl PtyProcess {
    /// Starts `spec.command` on a fresh console; `env` shapes what it inherits around `spec.env`.
    pub fn spawn(spec: &SpawnSpec, env: &ChildEnv) -> Result<Self> {
        let (program, args) = spec
            .command
            .split_first()
            .context("spawn command is empty")?;
        // In this order: of two with a name, whatever its capitals, the later one is what the child sees.
        let set: Vec<(&str, &str)> = env
            .defaults
            .iter()
            .copied()
            .chain(spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .chain(env.forced.iter().copied())
            .collect();
        let console = Console::spawn(&Command {
            program,
            args,
            cwd: &spec.cwd,
            unset: env.unset,
            env: &set,
            cols: spec.cols,
            rows: spec.rows,
        })
        .with_context(|| format!("spawn {program}"))?;
        Ok(Self {
            console,
            reaped: AtomicBool::new(false),
            began_in: spec.cwd.clone(),
            said: Arc::default(),
        })
    }

    /// Hand this out once; later calls fail. It ends when the shell does.
    pub fn reader(&self) -> Result<Box<dyn Read + Send>> {
        Ok(Box::new(Hearing {
            output: self.console.reader()?,
            scanner: FolderScanner::default(),
            said: Arc::clone(&self.said),
        }))
    }

    /// Hand this out once; later calls fail.
    pub fn writer(&self) -> Result<Box<dyn Write + Send>> {
        Ok(Box::new(self.console.writer()?))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        Ok(self.console.resize(cols, rows)?)
    }

    /// Closes the console, which its programs hear; they may take their time.
    pub fn kill(&self) -> Result<()> {
        if self.has_exited() {
            bail!("child already exited");
        }
        self.console.close();
        Ok(())
    }

    /// Ends the shell; a no-op once it is gone.
    pub fn kill_hard(&self) -> Result<()> {
        if self.has_exited() {
            return Ok(());
        }
        self.console.end().context("end child")
    }

    pub fn pid(&self) -> Option<u32> {
        Some(self.console.pid())
    }

    /// Windows has no program in front of a terminal: it is told from what the lane's job lists, and is the shell's
    /// own number when only the shell is there. With it, when it began.
    pub fn front(&self) -> Option<(u32, u64)> {
        self.front_in(&self.rows(&[]))
    }

    /// [`Self::front`], told from `rows`, of [`Self::rows`].
    pub fn front_in(&self, rows: &[ProcessEntry]) -> Option<(u32, u64)> {
        if self.has_exited() {
            return None;
        }
        let pid = front_among(self.console.pid(), &self.listed(rows));
        let began = rows.iter().find(|e| e.pid == pid).map_or(0, |e| e.began);
        Some((pid, began))
    }

    /// The rows of the table for this lane alone: opening every process of the computer to ask when it began costs.
    /// None once the shell ended, though what it started goes on: nothing is looked at in a lane that ended.
    pub fn rows<'a>(&self, _shared: &'a [ProcessEntry]) -> Cow<'a, [ProcessEntry]> {
        if self.has_exited() {
            return Cow::Owned(Vec::new());
        }
        let members = self.console.members();
        let mut rows = table_of(&members);
        // The table adds the parent of each, such as this service, parent of the shell: it is not of the lane.
        rows.retain(|row| members.contains(&row.pid));
        Cow::Owned(rows)
    }

    /// The processes of the lane, those of `rows`, with what each of them says.
    fn listed(&self, rows: &[ProcessEntry]) -> Vec<Member> {
        rows.iter()
            .filter_map(|row| {
                let (name, line) = named(row.pid)?;
                Some(Member {
                    pid: row.pid,
                    ppid: row.ppid,
                    began: row.began,
                    name,
                    line,
                })
            })
            .collect()
    }

    /// The name of the program `pid`; an agent that Node runs has the agent's.
    pub fn program_name(&self, pid: u32) -> Option<String> {
        let (name, line) = named(pid)?;
        Some(agent_of(&name, &line).map_or(name, String::from))
    }

    /// The folder of the lane whose shell is `shell`, with `front` in front of it: an agent's own; else the last one
    /// the prompt said, since a shell of Windows does not move its process; else the one the lane began in.
    pub fn folder(&self, front: Option<u32>, shell: u32) -> Option<PathBuf> {
        let front = front.unwrap_or(shell);
        let agents = self
            .program_name(front)
            .filter(|name| is_agent(name))
            .and_then(|_| own_folder(front));
        agents
            .or_else(|| lock(&self.said).clone())
            .or_else(|| Some(self.began_in.clone()))
    }

    /// The memory of the agent `leader` and of what is its own, in KiB, chosen as its stop chooses.
    pub fn footprint_kib(&self, table: &[ProcessEntry], leader: u32) -> u64 {
        stop::members_of(table, &self.console.members(), leader)
            .into_iter()
            .filter_map(phys_footprint)
            .sum::<u64>()
            / 1024
    }

    /// Stops the agent `leader` and what is its own, never the shell; false when that cannot be done.
    pub fn stop(
        &self,
        _table: &[ProcessEntry],
        leader: ProcessEntry,
        _shell: ProcessEntry,
        grace: Duration,
        tell: &dyn Fn(String),
    ) -> bool {
        let agent = (leader.pid, leader.began);
        let Some(plan) = stop::plan_of(self.console.members(), agent) else {
            return false;
        };
        stop::end_listed(&plan, &|| self.console.members(), grace, tell);
        true
    }

    /// Where the service writes its own answers to the program: as keys, since the console swallows them otherwise.
    pub fn answers(&self, writer: &PtyWriter) -> PtyWriter {
        Arc::new(Mutex::new(Box::new(AsKeys(Arc::clone(writer)))))
    }

    pub fn has_exited(&self) -> bool {
        self.reaped.load(Ordering::SeqCst)
    }

    /// Blocks until the child exits.
    pub fn wait(&self) -> Result<Option<i32>> {
        let code = self.console.wait().context("wait for child")?;
        self.reaped.store(true, Ordering::SeqCst);
        // Windows writes its own endings, such as that of a closed console, with the highest bit set.
        Ok(Some(code as i32))
    }
}

/// Nothing is read for all the lanes together: each reads its own, with [`PtyProcess::rows`].
pub fn shared_table() -> Vec<ProcessEntry> {
    Vec::new()
}

/// The program's name and, where it is needed to tell an agent, its command line.
fn named(pid: u32) -> Option<(String, String)> {
    let name = process_name(pid)?;
    let line = if name.eq_ignore_ascii_case("node") {
        command_line(pid).unwrap_or_default()
    } else {
        String::new()
    };
    Some((name, line))
}

/// What the console shows, with the folder its prompt says noted on the way.
struct Hearing<R> {
    output: R,
    scanner: FolderScanner,
    said: Arc<Mutex<Option<PathBuf>>>,
}

impl<R: Read> Read for Hearing<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.output.read(into)?;
        if let Some(folder) = self.scanner.feed(&into[..read]) {
            *lock(&self.said) = Some(folder);
        }
        Ok(read)
    }
}

/// Writes text as `as_keys` does, whole.
struct AsKeys(PtyWriter);

impl Write for AsKeys {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        lock(&self.0).write_all(&as_keys(&String::from_utf8_lossy(data)))?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        lock(&self.0).flush()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// True for the error a reader sees when the console's end of the pipe is gone.
pub fn is_pty_closed(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::BrokenPipe
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyra_os::processes::process_table;
    use std::collections::BTreeMap;
    use std::time::Instant;

    fn spawn(command: &[&str]) -> PtyProcess {
        let spec = SpawnSpec {
            command: command.iter().map(|s| s.to_string()).collect(),
            cwd: std::env::temp_dir(),
            env: BTreeMap::new(),
            cols: 80,
            rows: 24,
            title: None,
        };
        let env = ChildEnv {
            unset: &[],
            defaults: &[],
            forced: &[],
        };
        PtyProcess::spawn(&spec, &env).expect("spawn")
    }

    #[test]
    fn a_lane_that_ended_lists_nothing_though_what_it_started_goes_on() {
        let process = spawn(&[
            "cmd",
            "/d",
            "/c",
            "start",
            "/b",
            "ping",
            "-n",
            "30",
            "127.0.0.1",
        ]);
        process.wait().expect("wait");

        assert!(!process.console.members().is_empty(), "ping goes on");
        assert!(process.rows(&[]).is_empty());
        assert_eq!(process.front(), None);
    }

    #[test]
    fn a_shell_that_ended_is_no_error_to_end() {
        let process = spawn(&["cmd", "/d", "/c", "exit"]);
        process.wait().expect("wait");
        assert!(process.has_exited());
        process.kill_hard().expect("left alone");
    }

    /// What was written to it, whole.
    struct Written(Arc<Mutex<Vec<u8>>>);

    impl Write for Written {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            lock(&self.0).extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn an_answer_of_the_service_is_written_as_keys() {
        let written = Arc::default();
        let writer: PtyWriter = Arc::new(Mutex::new(Box::new(Written(Arc::clone(&written)))));
        let answer = "\x1b]7501;?\x1b\\";

        AsKeys(writer).write_all(answer.as_bytes()).expect("write");

        assert_eq!(*lock(&written), as_keys(answer));
    }

    #[test]
    fn what_started_the_shell_is_not_of_the_lane() {
        let process = spawn(&["cmd", "/d", "/k"]);
        let rows = process.rows(&[]);
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row.pid != std::process::id()));
    }

    /// Prints how long it takes, and asserts nothing of the time: the log of CI is where it is read.
    #[test]
    fn one_look_at_a_lane_is_timed() {
        let process = spawn(&["cmd", "/d", "/k"]);
        let timed = |look: &dyn Fn() -> Option<(u32, u64)>| {
            let start = Instant::now();
            for _ in 0..20 {
                assert!(look().is_some());
            }
            start.elapsed() / 20
        };

        let before = timed(&|| process.front_in(&process_table()));
        let after = timed(&|| process.front());

        // Past the capture of the test runner, so that a run that passes shows it.
        let _ = writeln!(
            io::stderr(),
            "one look at a lane: {before:?} reading the whole table, {after:?} reading the lane's own ({} processes)",
            process_table().len()
        );
        process.kill_hard().expect("kill");
        process.wait().expect("wait");
    }
}
