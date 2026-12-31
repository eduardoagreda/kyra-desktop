//! The processes of the machine: who runs, below whom, and what each one is.

#[cfg(any(windows, test))]
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(any(target_os = "macos", test))]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(unix)]
use unix::{exists as exists_here, programs_in as system_programs_in};
#[cfg(windows)]
use windows as system;
#[cfg(windows)]
use windows::{exists as exists_here, programs_in as system_programs_in};

/// One row of the kernel's process table: enough to walk a process tree and its groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessEntry {
    pub pid: u32,
    pub ppid: u32,
    pub pgid: u32,
    /// When it began, in the system's own units, to compare two processes: 0 where the system is not asked.
    pub began: u64,
}

/// Every process the kernel lists, read once; a process that vanishes mid-read is left out.
pub fn process_table() -> Vec<ProcessEntry> {
    system::process_table()
}

/// [`process_table`] of `pids` and of what is above each one, and of no other: asking a process of Windows when it
/// began opens it, and a computer runs hundreds.
#[cfg(windows)]
pub fn table_of(pids: &[u32]) -> Vec<ProcessEntry> {
    system::table_of(pids)
}

/// Those of `rows`, each a number and its parent's, that are of `pids` or above one of them.
#[cfg(any(windows, test))]
fn with_parents(rows: &[(u32, u32)], pids: &[u32]) -> Vec<(u32, u32)> {
    let parents: HashMap<u32, u32> = rows.iter().copied().collect();
    let mut wanted = HashSet::new();
    for &pid in pids {
        let mut at = pid;
        // One already wanted has its parents wanted too, and ends a ring.
        while let Some(&parent) = parents.get(&at).filter(|_| wanted.insert(at)) {
            at = parent;
        }
    }
    let wanted = rows.iter().filter(|(pid, _)| wanted.contains(pid));
    wanted.copied().collect()
}

/// The plain program name of `pid`: argv[0]'s basename. On Windows, its file's name without `.exe`.
pub fn process_name(pid: u32) -> Option<String> {
    system::process_name(pid)
}

/// The folder `pid` works in; `None` when it cannot be read. Always `None` on Windows, where a shell does not move
/// its process: the folder of a lane comes from its prompt, and that of an agent from [`own_folder`].
pub fn process_cwd(pid: u32) -> Option<PathBuf> {
    system::process_cwd(pid)
}

/// The folder the program `pid` has as its own, for one that moves with its process, as an agent does; `None` when it
/// cannot be read.
#[cfg(windows)]
pub fn own_folder(pid: u32) -> Option<PathBuf> {
    system::own_folder(pid)
}

/// The command line `pid` was started with, whole; `None` when it cannot be read.
#[cfg(windows)]
pub fn command_line(pid: u32) -> Option<String> {
    system::command_line(pid)
}

/// The memory `pid` takes, in bytes. On Windows its private working set, the "Memory" column of Task Manager, or,
/// where the system does not say it, its private bytes.
pub fn phys_footprint(pid: u32) -> Option<u64> {
    system::phys_footprint(pid)
}

/// Each process whose program is a file directly in `folder`, with that file. None on Unix, where nothing asks yet.
pub fn programs_in(folder: &Path) -> Vec<(u32, PathBuf)> {
    system_programs_in(folder)
}

/// Every process below `root` in `table`, children before grandchildren; `root` itself is not included. A process
/// that began before the one with its parent's number is not its child: the number was given again.
pub fn descendants(table: &[ProcessEntry], root: u32) -> Vec<ProcessEntry> {
    let mut found: Vec<ProcessEntry> = Vec::new();
    let began = table.iter().find(|e| e.pid == root).map_or(0, |e| e.began);
    let mut parents = vec![(root, began)];
    while let Some((parent, began)) = parents.pop() {
        for entry in table.iter().filter(|e| e.ppid == parent && e.pid != root) {
            let older = entry.began != 0 && entry.began < began;
            if !older && !found.iter().any(|f| f.pid == entry.pid) {
                found.push(*entry);
                parents.push((entry.pid, entry.began));
            }
        }
    }
    found
}

/// Whether there is a process `pid`, for waiting until one is gone: someone else's counts, and so does one that ended
/// and nobody collected. Windows has no such thing: one that ended is gone, whoever still holds it.
/// [`crate::ending::is_running`] differs: it counts this user's alone. A number that cannot be signalled answers false.
pub fn exists(pid: u32) -> bool {
    exists_here(pid)
}

/// The last part of a path, as a program is named.
#[cfg(any(unix, test))]
fn basename(path: &[u8]) -> Option<String> {
    let name = path.rsplit(|&b| b == b'/').next()?;
    let name = std::str::from_utf8(name).ok()?;
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::ended::Ended;
    use crate::pid::signalable;
    #[cfg(unix)]
    use std::process::Command;

    fn entry(pid: u32, ppid: u32) -> ProcessEntry {
        ProcessEntry {
            pid,
            ppid,
            pgid: pid,
            began: 0,
        }
    }

    #[test]
    fn a_child_older_than_its_parent_is_not_its_child() {
        let born = |pid, ppid, began| ProcessEntry {
            began,
            ..entry(pid, ppid)
        };
        // 30 was begun by an earlier process that had the number 20; 40 is below it.
        let table = [
            born(20, 10, 500),
            born(30, 20, 400),
            born(31, 20, 600),
            born(40, 30, 450),
        ];
        let pids: Vec<_> = descendants(&table, 20).iter().map(|e| e.pid).collect();
        assert_eq!(pids, vec![31]);
    }

    #[test]
    fn only_the_processes_asked_for_and_those_above_them_are_read() {
        // 10 -> 20 -> 30; 40 is apart; 50 and 60 say each other to be the parent; 70's parent is gone.
        let rows = [
            (10, 0),
            (20, 10),
            (30, 20),
            (40, 10),
            (50, 60),
            (60, 50),
            (70, 99),
        ];
        let asked = |pids: &[u32]| {
            let mut found: Vec<u32> = with_parents(&rows, pids).iter().map(|r| r.0).collect();
            found.sort_unstable();
            found
        };
        assert_eq!(asked(&[30, 20]), vec![10, 20, 30]);
        assert_eq!(asked(&[50, 70, 8]), vec![50, 60, 70]);
    }

    #[test]
    fn descendants_are_the_whole_subtree_and_nothing_beside_it() {
        // 1 -> 10 (shell) -> 20 (agent) -> 30, 31 -> 40; 11 is the shell's sibling, 21 the agent's.
        let table = [
            entry(10, 1),
            entry(11, 1),
            entry(20, 10),
            entry(21, 10),
            entry(30, 20),
            entry(31, 20),
            entry(40, 31),
        ];
        let mut pids: Vec<_> = descendants(&table, 20).iter().map(|e| e.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, vec![30, 31, 40]);
        assert_eq!(descendants(&table, 40).len(), 0);
    }

    #[test]
    fn a_ppid_cycle_does_not_loop_or_repeat() {
        let table = [entry(20, 30), entry(30, 20), entry(31, 30)];
        let mut pids: Vec<_> = descendants(&table, 20).iter().map(|e| e.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, vec![30, 31]);
    }

    #[cfg(unix)]
    #[test]
    fn this_process_is_in_the_table_with_a_footprint() {
        let me = std::process::id();
        let table = process_table();
        // SAFETY: plain syscalls without arguments.
        let (ppid, pgid) = unsafe { (libc::getppid(), libc::getpgrp()) };
        let (ppid, pgid) = (ppid.try_into().unwrap(), pgid.try_into().unwrap());
        let mine: Vec<_> = table.iter().filter(|e| e.pid == me).collect();
        assert_eq!(
            mine,
            vec![&ProcessEntry {
                pid: me,
                ppid,
                pgid,
                began: 0
            }]
        );
        assert!(table.len() > 1, "more than this process runs");
        assert!(phys_footprint(me).unwrap_or(0) > 0);
    }

    #[cfg(unix)]
    #[test]
    fn one_that_ended_exists_until_it_is_collected() {
        let mut child = Ended(Command::new("/bin/sleep").arg("5").spawn().expect("sleep"));
        let pid = child.0.id();
        assert!(exists(pid));
        child.0.kill().expect("kill");
        assert!(exists(pid), "nobody collected it");
        child.0.wait().expect("wait");
        assert!(!exists(pid));
    }

    #[test]
    fn a_number_that_is_no_process_is_never_signalled() {
        for pid in [0, u32::MAX] {
            // Checked first: with the guard broken, the call below would reach every process of the person.
            assert_eq!(signalable(pid), None, "{pid}");
            assert!(!exists(pid), "{pid}");
        }
    }
}
