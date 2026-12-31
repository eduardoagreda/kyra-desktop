//! No request to end that every program hears: each member is ended, and what it begins meanwhile.

use super::StopPlan;
use crate::pid::signalable;
use crate::processes::windows::{began, began_of, open, running};
use crate::processes::{process_table, ProcessEntry};
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER;
use windows_sys::Win32::System::Threading::{
    TerminateProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

/// How long the ended processes get to be gone, beyond the grace, before the stop reports done anyway.
const SETTLE: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(20);

pub(super) fn plan_of(members: Vec<u32>, leader: u32) -> Option<StopPlan> {
    signalable(leader)?;
    if !members.contains(&leader) {
        return None;
    }
    let first = began(leader)?;
    let born: Vec<(u32, u64)> = members
        .into_iter()
        .filter(|&pid| signalable(pid).is_some() && pid != std::process::id())
        .filter_map(|pid| Some((pid, began(pid)?)))
        .filter(|&(_, born)| born >= first)
        .collect();
    let members: Vec<u32> = born.iter().map(|&(pid, _)| pid).collect();
    Some(StopPlan {
        group: leader,
        strays: members.iter().copied().filter(|&p| p != leader).collect(),
        members,
        born,
    })
}

/// A process of the plan, held so that its number is given to no other.
struct Held {
    pid: u32,
    born: u64,
    process: OwnedHandle,
    /// Why it could not be ended, if it could not.
    refused: Option<io::Error>,
}

/// Holds the process that has the number `pid` and began at `born`; `None` if it is gone.
fn hold(pid: u32, born: u64, tell: &dyn Fn(String)) -> Option<Held> {
    let process = match open(pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) {
        Ok(process) => process,
        Err(error) => {
            if !is_gone(&error) {
                tell(format!("cannot open pid {pid}: {error}"));
            }
            return None;
        }
    };
    (began_of(process.as_raw_handle()) == Some(born)).then_some(Held {
        pid,
        born,
        process,
        refused: None,
    })
}

fn is_gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
        || error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32)
}

/// Those of `table` that a held process began and that are not held yet.
fn begun_by(held: &[Held], table: &[ProcessEntry]) -> Vec<(u32, u64)> {
    table
        .iter()
        .filter(|e| e.began != 0 && signalable(e.pid).is_some() && e.pid != std::process::id())
        .filter(|e| held.iter().all(|h| h.pid != e.pid))
        .filter(|e| held.iter().any(|h| h.pid == e.ppid && e.began >= h.born))
        .map(|e| (e.pid, e.began))
        .collect()
}

pub(super) fn end(plan: &StopPlan, grace: Duration, tell: &dyn Fn(String)) {
    let deadline = Instant::now() + grace + SETTLE;
    let mut held: Vec<Held> = plan
        .born
        .iter()
        .filter_map(|&(pid, born)| hold(pid, born, tell))
        .collect();
    loop {
        for one in &mut held {
            let process = one.process.as_raw_handle();
            // SAFETY: an open handle that allows it.
            if running(process) && unsafe { TerminateProcess(process, 1) } == 0 {
                one.refused = Some(io::Error::last_os_error());
            }
        }
        let new: Vec<Held> = begun_by(&held, &process_table())
            .into_iter()
            .filter_map(|(pid, born)| hold(pid, born, tell))
            .collect();
        let left = |held: &[Held]| held.iter().any(|h| running(h.process.as_raw_handle()));
        if new.is_empty() && !left(&held) {
            return;
        }
        held.extend(new);
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(POLL);
    }
    for one in held {
        // One that was ending already refuses to be ended again, and is gone by now.
        if let Some(error) = one.refused.filter(|_| running(one.process.as_raw_handle())) {
            tell(format!("cannot end pid {}: {error}", one.pid));
        }
    }
}

pub(super) fn kill_hard(pid: u32) -> io::Result<()> {
    signalable(pid).ok_or(io::ErrorKind::InvalidInput)?;
    let process = match open(pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) {
        Ok(process) => process,
        Err(error) if is_gone(&error) => return Ok(()),
        Err(error) => return Err(error),
    };
    let process = process.as_raw_handle();
    // SAFETY: an open handle that allows it.
    if unsafe { TerminateProcess(process, 1) } == 0 {
        let error = io::Error::last_os_error();
        if running(process) {
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{end, kill_hard, plan, plan_of};
    use super::*;
    use crate::ended::Ended;
    use crate::processes::{descendants, exists};
    use std::cell::RefCell;
    use std::process::{Command, Stdio};

    fn ping() -> Ended {
        Ended(
            Command::new("ping")
                .args(["-n", "60", "127.0.0.1"])
                .stdout(Stdio::null())
                .spawn()
                .expect("ping"),
        )
    }

    /// A shell that runs one `ping` after another, so that ending the first alone would begin the second.
    fn agent() -> Ended {
        Ended(
            Command::new("cmd")
                .args([
                    "/c",
                    "ping -n 60 127.0.0.1 >nul & ping -n 60 127.0.0.1 >nul",
                ])
                .spawn()
                .expect("cmd"),
        )
    }

    fn row(table: &[ProcessEntry], pid: u32) -> ProcessEntry {
        *table.iter().find(|e| e.pid == pid).expect("listed")
    }

    /// The table once `pid` has started something.
    fn with_a_child(pid: u32) -> Vec<ProcessEntry> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let table = process_table();
            if !descendants(&table, pid).is_empty() || Instant::now() >= deadline {
                return table;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// No system gives a process a number this high: it stands for a shell and is nobody's.
    const NOBODYS: ProcessEntry = ProcessEntry {
        pid: 1_000_000_000,
        ppid: 1,
        pgid: 1_000_000_000,
        began: 0,
    };

    #[test]
    fn ending_a_plan_leaves_nothing_of_the_tree() {
        let mut agent = agent();
        let pid = agent.0.id();
        let table = with_a_child(pid);
        let plan = plan(&table, row(&table, pid), NOBODYS).expect("a plan");
        let children: Vec<u32> = descendants(&table, pid).iter().map(|e| e.pid).collect();
        assert!(!children.is_empty(), "it started something");
        // Without the children of the plan: they are found while it is ended.
        let only_the_agent = StopPlan {
            born: plan.born[..1].to_vec(),
            ..plan
        };
        let told = RefCell::new(Vec::new());
        end(&only_the_agent, Duration::from_secs(5), &|said| {
            told.borrow_mut().push(said)
        });
        assert_eq!(told.into_inner(), Vec::<String>::new());
        agent.0.wait().expect("wait");
        assert!(!exists(pid));
        assert!(children.iter().all(|&child| !exists(child)), "{children:?}");
    }

    #[test]
    fn a_number_given_again_is_not_ended() {
        let mut other = ping();
        let pid = other.0.id();
        let stale = StopPlan {
            group: pid,
            strays: vec![],
            members: vec![pid],
            born: vec![(pid, began(pid).expect("began") - 1)],
        };
        end(&stale, Duration::ZERO, &|_| {});
        assert!(other.0.try_wait().expect("asked").is_none());
    }

    #[test]
    fn a_plan_of_members_leaves_out_what_began_before_the_agent() {
        let shell = ping();
        thread::sleep(Duration::from_millis(50));
        let (agent, stray) = (ping(), ping());
        let (shell, pid, stray) = (shell.0.id(), agent.0.id(), stray.0.id());
        let plan = plan_of(vec![shell, pid, stray], pid).expect("a plan");
        assert_eq!(plan.members, vec![pid, stray]);
        assert_eq!(plan_of(vec![shell], pid), None);
        end(&plan, Duration::from_secs(5), &|_| {});
        assert!(!exists(pid) && !exists(stray));
        assert!(exists(shell));
    }

    #[test]
    fn killing_one_that_is_running_or_gone() {
        let mut child = ping();
        let pid = child.0.id();
        kill_hard(pid).expect("kill");
        assert_eq!(child.0.wait().expect("wait").code(), Some(1));
        kill_hard(pid).expect("already gone");
    }
}
