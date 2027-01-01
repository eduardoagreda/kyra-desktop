//! No request to end that every program hears: each member is ended, and what it begins meanwhile.

use super::{of_the_agent, StopPlan};
use crate::pid::signalable;
use crate::processes::windows::{began_of, end_process, ended_of, open, running};
use crate::processes::{process_table, table_of, ProcessEntry};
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
/// How long those ended as the time runs out get to be gone, before what is left is told.
const LAST: Duration = Duration::from_millis(200);
const POLL: Duration = Duration::from_millis(20);

pub(super) fn plan_of(members: Vec<u32>, leader: (u32, u64)) -> Option<StopPlan> {
    let born = born_of(&table_of(&members), &members, leader)?;
    let members: Vec<u32> = born.iter().map(|&(pid, _)| pid).collect();
    let (agent, _) = leader;
    Some(StopPlan {
        group: agent,
        strays: members.iter().copied().filter(|&p| p != agent).collect(),
        members,
        born,
    })
}

/// Those of `members` that are of the agent `leader`, its number and when it began, as `table` has them; `None` when
/// it cannot be told, or the number is another's by now.
pub(super) fn born_of(
    table: &[ProcessEntry],
    members: &[u32],
    leader: (u32, u64),
) -> Option<Vec<(u32, u64)>> {
    let (agent, first) = leader;
    signalable(agent)?;
    if !members.contains(&agent) {
        return None;
    }
    let began = table.iter().find(|e| e.pid == agent)?.began;
    // Not one that cannot be read.
    (first != 0 && began == first).then(|| chosen(table, members, leader, None))
}

/// [`of_the_agent`], without this process or a number that cannot be signalled.
fn chosen(
    table: &[ProcessEntry],
    members: &[u32],
    leader: (u32, u64),
    orphans_until: Option<u64>,
) -> Vec<(u32, u64)> {
    let mut chosen = of_the_agent(table, members, leader, orphans_until);
    chosen.retain(|&(pid, _)| signalable(pid).is_some() && pid != std::process::id());
    chosen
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

/// When the last of `held` exited: `None` while one still runs.
fn last_exit(held: &[Held]) -> Option<u64> {
    let ended = |one: &Held| {
        let process = one.process.as_raw_handle();
        (!running(process)).then(|| ended_of(process).unwrap_or(0))
    };
    // With none held there is no exit to compare with, and no orphan counts.
    held.iter()
        .try_fold(0, |last, one| Some(last.max(ended(one)?)))
}

pub(super) fn end(plan: &StopPlan, grace: Duration, tell: &dyn Fn(String)) {
    end_all(plan, grace, tell, &|held| begun_by(held, &process_table()));
}

pub(super) fn end_listed(
    plan: &StopPlan,
    members: &dyn Fn() -> Vec<u32>,
    grace: Duration,
    tell: &dyn Fn(String),
) {
    let leader = plan
        .born
        .iter()
        .copied()
        .find(|&(pid, _)| pid == plan.group);
    end_all(plan, grace, tell, &|held| {
        // The list first: what it holds is then in the table, unless it is gone.
        let listed = members();
        let table = process_table();
        let mut found = begun_by(held, &table);
        if let Some(leader) = leader {
            found.extend(chosen(&table, &listed, leader, last_exit(held)));
        }
        found
    });
}

/// The processes, each with when it began, that a pass of a stop finds from those held.
type Found<'a> = dyn Fn(&[Held]) -> Vec<(u32, u64)> + 'a;

/// Ends what `plan` names, and then whatever `more` finds from those held, until nothing is left or the time is up.
fn end_all(plan: &StopPlan, grace: Duration, tell: &dyn Fn(String), more: &Found) {
    let deadline = Instant::now() + grace + SETTLE;
    let mut held: Vec<Held> = plan
        .born
        .iter()
        .filter_map(|&(pid, born)| hold(pid, born, tell))
        .collect();
    // One that could not be held is tried, and told, only once.
    let mut tried: Vec<(u32, u64)> = Vec::new();
    let mut found = |held: &[Held]| {
        let mut new: Vec<Held> = Vec::new();
        for (pid, born) in more(held) {
            if !tried.contains(&(pid, born)) && held.iter().all(|h| h.pid != pid) {
                tried.push((pid, born));
                new.extend(hold(pid, born, tell));
            }
        }
        new
    };
    let left = |held: &[Held]| held.iter().any(|h| running(h.process.as_raw_handle()));
    loop {
        // Asked before the look: one still running then may begin another after it.
        let gone = !left(&held);
        terminate(&mut held);
        let new = found(&held);
        if new.is_empty() && gone {
            return;
        }
        held.extend(new);
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(POLL);
    }
    // Those of the last pass are held and not yet ended. The system ends one a moment after it is told to.
    let settle = |held: &mut [Held]| {
        terminate(held);
        let last = Instant::now() + LAST;
        while left(held) && Instant::now() < last {
            thread::sleep(POLL);
        }
    };
    settle(&mut held);
    // What was begun meanwhile: one more look, and no more, so that the stop ends.
    let late = found(&held);
    if !late.is_empty() {
        held.extend(late);
        settle(&mut held);
    }
    // One that was ending already refuses to be ended again, and is gone by now.
    for one in held
        .into_iter()
        .filter(|h| running(h.process.as_raw_handle()))
    {
        match one.refused {
            Some(error) => tell(format!("cannot end pid {}: {error}", one.pid)),
            None => tell(format!("pid {} is still running", one.pid)),
        }
    }
}

/// Ends each of `held` that still runs, and keeps why one could not be.
fn terminate(held: &mut [Held]) {
    for one in held {
        let process = one.process.as_raw_handle();
        // SAFETY: an open handle that allows it.
        if running(process) && unsafe { TerminateProcess(process, 1) } == 0 {
            one.refused = Some(io::Error::last_os_error());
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
    end_process(process.as_raw_handle())
}

#[cfg(test)]
mod tests {
    use super::super::{end, end_listed, kill_hard, plan, plan_of};
    use super::*;
    use crate::ended::Ended;
    use crate::job::Job;
    use crate::processes::windows::began;
    use crate::processes::{descendants, exists, process_name};
    use crate::win;
    use std::cell::{Cell, RefCell};
    use std::io::Write;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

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
        let agent = (pid, began(pid).expect("began"));
        let plan = plan_of(vec![shell, pid, stray], agent).expect("a plan");
        // The other is this process's, which is older than the agent: not the agent's.
        assert_eq!(plan.members, vec![pid]);
        assert_eq!(plan_of(vec![shell], agent), None);
        end(&plan, Duration::from_secs(5), &|_| {});
        assert!(!exists(pid));
        assert!(exists(shell) && exists(stray));
    }

    #[test]
    fn what_the_lanes_list_shows_while_it_is_stopped_is_ended_too() {
        let job = Job::new().expect("job");
        let assign = |child: &Ended| {
            // SAFETY: two handles that live through the call.
            win::check(unsafe { AssignProcessToJobObject(job.handle(), child.0.as_raw_handle()) })
                .expect("assign");
        };
        let before = ping();
        assign(&before);
        thread::sleep(Duration::from_millis(50));
        let mut agent = Ended(
            Command::new("cmd")
                .arg("/q")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .expect("cmd"),
        );
        assign(&agent);
        let pid = agent.0.id();
        // The inner shell ends at once: what it started has no parent in the table. The agent then waits on its own.
        agent
            .0
            .stdin
            .as_mut()
            .expect("stdin")
            .write_all(b"cmd /c start /b ping -n 60 127.0.0.1\r\nping -n 60 127.0.0.1\r\n")
            .expect("said");
        let after = ping();
        assign(&after);
        let (before, after) = (before.0.id(), after.0.id());
        let deadline = Instant::now() + Duration::from_secs(10);
        let pings = loop {
            let table = process_table();
            let pings: Vec<ProcessEntry> = job
                .members()
                .into_iter()
                .filter(|&p| p != before && p != after)
                .filter(|&p| process_name(p).is_some_and(|n| n.eq_ignore_ascii_case("ping")))
                .filter_map(|p| table.iter().find(|e| e.pid == p).copied())
                .collect();
            let orphan = |e: &ProcessEntry| table.iter().all(|parent| parent.pid != e.ppid);
            if pings.iter().any(|e| e.ppid == pid) && pings.iter().any(orphan) {
                break pings;
            }
            assert!(Instant::now() < deadline, "{pings:?}");
            thread::sleep(Duration::from_millis(20));
        };
        // As planned before the orphan was there.
        let plan = plan_of(vec![pid], (pid, began(pid).expect("began"))).expect("a plan");
        let told = RefCell::new(Vec::new());
        end_listed(&plan, &|| job.members(), Duration::from_secs(5), &|said| {
            told.borrow_mut().push(said)
        });
        assert_eq!(told.into_inner(), Vec::<String>::new());
        agent.0.wait().expect("wait");
        assert!(pings.iter().all(|e| !exists(e.pid)), "{pings:?}");
        assert!(exists(before) && exists(after), "not the agent's");
    }

    #[test]
    fn what_is_found_as_the_time_runs_out_is_ended_too() {
        let late = ping();
        let pid = late.0.id();
        let born = began(pid).expect("began");
        let nothing = StopPlan {
            group: pid,
            strays: vec![],
            members: vec![],
            born: vec![],
        };
        let told = RefCell::new(Vec::new());
        let tell = |said| told.borrow_mut().push(said);
        // The first pass takes all of the time, and finds one.
        end_all(&nothing, Duration::ZERO, &tell, &|_| {
            thread::sleep(SETTLE + Duration::from_millis(50));
            vec![(pid, born)]
        });
        assert!(!exists(pid));
        assert_eq!(told.into_inner(), Vec::<String>::new());
    }

    #[test]
    fn a_number_that_is_another_process_by_now_has_no_plan() {
        let other = ping();
        let pid = other.0.id();
        let born = began(pid).expect("began");
        assert!(plan_of(vec![pid], (pid, born)).is_some());
        assert_eq!(plan_of(vec![pid], (pid, born - 1)), None);
    }

    /// A stop of nothing but what the test gives it.
    fn plan_for(born: Vec<(u32, u64)>) -> StopPlan {
        StopPlan {
            group: 0,
            strays: vec![],
            members: vec![],
            born,
        }
    }

    #[test]
    fn what_was_begun_by_one_that_ended_during_a_look_is_ended_too() {
        let (agent, late) = (ping(), ping());
        let (pid, child) = (agent.0.id(), late.0.id());
        let plan = plan_for(vec![(pid, began(pid).expect("began"))]);
        let born = began(child).expect("began");
        let looks = Cell::new(0);
        end_all(&plan, Duration::from_secs(5), &|_| {}, &|_| {
            looks.set(looks.get() + 1);
            match looks.get() {
                // The agent is gone by the end of the first look, which missed what it had just begun.
                1 => {
                    while exists(pid) {
                        thread::sleep(Duration::from_millis(5));
                    }
                    vec![]
                }
                _ => vec![(child, born)],
            }
        });
        assert!(!exists(child));
    }

    #[test]
    fn what_is_begun_during_the_last_look_is_ended_too() {
        let (found, late) = (ping(), ping());
        let (one, two) = (found.0.id(), late.0.id());
        let born = [one, two].map(|pid| began(pid).expect("began"));
        let looks = Cell::new(0);
        let told = RefCell::new(Vec::new());
        let tell = |said| told.borrow_mut().push(said);
        end_all(&plan_for(vec![]), Duration::ZERO, &tell, &|_| {
            looks.set(looks.get() + 1);
            if looks.get() == 1 {
                // The whole of the time.
                thread::sleep(SETTLE + Duration::from_millis(50));
                return vec![(one, born[0])];
            }
            vec![(two, born[1])]
        });
        assert!(!exists(one) && !exists(two));
        assert_eq!(told.into_inner(), Vec::<String>::new());
    }

    #[test]
    fn the_last_exit_is_the_latest_once_all_of_those_held_have_ended() {
        assert_eq!(last_exit(&[]), Some(0));
        let (mut first, mut second) = (ping(), ping());
        let held: Vec<Held> = [&first, &second]
            .iter()
            .map(|child| {
                let pid = child.0.id();
                let born = began(pid).expect("began");
                hold(pid, born, &|said| panic!("{said}")).expect("held")
            })
            .collect();
        assert_eq!(last_exit(&held), None);
        first.0.kill().expect("kill");
        first.0.wait().expect("wait");
        assert_eq!(last_exit(&held), None);
        thread::sleep(Duration::from_millis(50));
        second.0.kill().expect("kill");
        second.0.wait().expect("wait");
        let ended = |child: &Ended| ended_of(child.0.as_raw_handle()).expect("ended");
        assert!(ended(&second) > ended(&first));
        assert_eq!(last_exit(&held), Some(ended(&second)));
    }

    #[test]
    fn the_members_of_an_agent_are_those_its_plan_would_end() {
        let shell = ping();
        thread::sleep(Duration::from_millis(50));
        let agent = ping();
        let (shell, agent) = (shell.0.id(), agent.0.id());
        let table = process_table();
        let of = |members: &[u32]| super::super::members_of(&table, members, agent);
        assert_eq!(of(&[shell, agent]), vec![agent]);
        assert_eq!(of(&[shell]), Vec::<u32>::new());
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
