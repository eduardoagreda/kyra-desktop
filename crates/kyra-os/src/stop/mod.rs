//! Stopping a program and everything it started, never the shell that started it.

use crate::pid::signalable;
use crate::processes::{descendants, ProcessEntry};
use std::io;
use std::time::Duration;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

/// What a stop signals: the agent's process group, plus every descendant that left it for a group of its own.
/// Windows has no groups: there it is each member, known by when it began.
#[derive(Debug, PartialEq)]
#[cfg_attr(windows, allow(dead_code))]
pub struct StopPlan {
    group: u32,
    strays: Vec<u32>,
    /// Every process expected gone afterwards: the leader and all its descendants.
    members: Vec<u32>,
    /// Each member and when it began: a number may be given again.
    #[cfg(windows)]
    born: Vec<(u32, u64)>,
}

/// Plans the stop of `leader`'s tree from one table snapshot. `None` when the leader is the shell or shares
/// its group, or has a number that cannot be signalled: nothing in the plan may ever reach the shell's pid or group.
pub fn plan(table: &[ProcessEntry], leader: ProcessEntry, shell: ProcessEntry) -> Option<StopPlan> {
    let unsafe_pid = |pid: u32| signalable(pid).is_none() || pid == shell.pid || pid == shell.pgid;
    if unsafe_pid(leader.pid) || unsafe_pid(leader.pgid) {
        return None;
    }
    let tree: Vec<ProcessEntry> = std::iter::once(leader)
        .chain(descendants(table, leader.pid))
        .filter(|e| !unsafe_pid(e.pid) && e.pgid != shell.pgid)
        .collect();
    Some(StopPlan {
        group: leader.pgid,
        strays: tree
            .iter()
            .filter(|e| e.pgid != leader.pgid)
            .map(|e| e.pid)
            .collect(),
        members: tree.iter().map(|e| e.pid).collect(),
        #[cfg(windows)]
        born: tree.iter().map(|e| (e.pid, e.began)).collect(),
    })
}

/// Those of `listed` that are of the agent `leader` (its number, and when it began), each with when it began. They
/// are the agent and, of those not older, each whose chain of parents reaches it, or breaks before it reaches a process
/// older than the agent: a parent that is gone, or whose number a younger process has, as Git Bash leaves its programs.
/// Such an orphan counts only when it began no later than `orphans_until`, if one is said.
///
/// One limit is known: Git Bash leaves what is put in the background without a parent in the table, so what the person
/// puts there after the agent began counts as the agent's. So does a second agent put there: of two in one lane the
/// oldest is taken to be in front, and stopping it ends the newer one too.
#[cfg(any(windows, test))]
fn of_the_agent(
    table: &[ProcessEntry],
    listed: &[u32],
    leader: (u32, u64),
    orphans_until: Option<u64>,
) -> Vec<(u32, u64)> {
    let (agent, first) = leader;
    let row = |pid: u32| table.iter().find(|e| e.pid == pid).copied();
    let is_its = |mut at: ProcessEntry| {
        // No chain is longer than the table, unless two say each other to be the parent.
        for _ in 0..table.len() {
            // Another that has the agent's number now is not the agent, and what it begins is not the agent's.
            if at.pid == agent {
                return at.began == first;
            }
            let parent = row(at.ppid);
            if at.ppid == agent && parent.is_none() {
                return true;
            }
            match parent.filter(|parent| parent.began <= at.began) {
                None => return orphans_until.is_none_or(|last| at.began <= last),
                Some(parent) if parent.began < first => return false,
                Some(parent) => at = parent,
            }
        }
        false
    };
    listed
        .iter()
        .filter_map(|&pid| row(pid))
        .filter(|e| e.began >= first && (e.pid != agent || e.began == first))
        .filter(|&e| is_its(e))
        .map(|e| (e.pid, e.began))
        .collect()
}

/// Plans the stop of the agent `leader`, its number and when it began, and of what it started among `members`, the list
/// of its lane's job, which also holds what the table no longer links to the agent. It chooses the agent's own: itself,
/// its descendants, and what was begun after it and left without a parent. The lane's shell, what was started apart
/// before the agent and what those began since are left out. `None` when the agent is not in the list or cannot be
/// read, or its number is another process's by now.
#[cfg(windows)]
pub fn plan_of(members: Vec<u32>, leader: (u32, u64)) -> Option<StopPlan> {
    windows::plan_of(members, leader)
}

/// Those of `members`, the list of a lane's job, that are of the agent `leader`, chosen as [`plan_of`] does, from a
/// `table` already read that holds them and what is above them; none when the agent is not in the list or cannot be
/// read.
#[cfg(windows)]
pub fn members_of(table: &[ProcessEntry], members: &[u32], leader: u32) -> Vec<u32> {
    let first = table
        .iter()
        .find(|e| e.pid == leader)
        .map_or(0, |e| e.began);
    let born = windows::born_of(table, members, (leader, first)).unwrap_or_default();
    born.into_iter().map(|(pid, _)| pid).collect()
}

/// Asks everything in `plan` to end, waits up to `grace` for all of it to be gone, then ends what is left. Blocks for
/// `grace` plus a settle time, and a moment more, at most. A signal that cannot be sent is told to `tell`. Windows has
/// no request that every program hears: it ends them at once, and whatever they begin meanwhile, until nothing is left.
pub fn end(plan: &StopPlan, grace: Duration, tell: &dyn Fn(String)) {
    system::end(plan, grace, tell)
}

/// [`end`] for a plan from [`plan_of`], with the lane's job at hand: each pass asks `members` again and chooses as
/// [`plan_of`] does, so what the agent's programs leave without a parent while it is stopped is ended too. One left
/// so counts only when it began no later than the last of the ended had exited: what the shell starts afterwards is
/// not the agent's.
#[cfg(windows)]
pub fn end_listed(
    plan: &StopPlan,
    members: &dyn Fn() -> Vec<u32>,
    grace: Duration,
    tell: &dyn Fn(String),
) {
    windows::end_listed(plan, members, grace, tell)
}

/// Ends the process `pid` without asking. One that is gone already is not an error.
pub fn kill_hard(pid: u32) -> io::Result<()> {
    system::kill_hard(pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::ended::Ended;
    use crate::pid::signalable;
    #[cfg(unix)]
    use std::cell::RefCell;
    use std::io;
    #[cfg(unix)]
    use std::io::Read;
    #[cfg(unix)]
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    #[cfg(unix)]
    use std::process::{Command, ExitStatus, Stdio};
    #[cfg(unix)]
    use std::thread;
    #[cfg(unix)]
    use std::time::Instant;

    fn entry(pid: u32, ppid: u32, pgid: u32) -> ProcessEntry {
        ProcessEntry {
            pid,
            ppid,
            pgid,
            began: 0,
        }
    }

    const SHELL: ProcessEntry = ProcessEntry {
        pid: 100,
        ppid: 1,
        pgid: 100,
        began: 0,
    };

    /// shell 100 -> agent 200 (group 200) -> 201, 202 in its group, 203 in group 203 -> 204 in group 203.
    fn table() -> Vec<ProcessEntry> {
        vec![
            SHELL,
            entry(200, 100, 200),
            entry(201, 200, 200),
            entry(202, 200, 200),
            entry(203, 200, 203),
            entry(204, 203, 203),
            entry(300, 1, 300),
        ]
    }

    #[test]
    fn the_plan_is_the_agents_group_plus_every_descendant_outside_it() {
        let plan = plan(&table(), entry(200, 100, 200), SHELL).expect("an agent tree");
        assert_eq!(plan.group, 200);
        let mut strays = plan.strays.clone();
        strays.sort_unstable();
        assert_eq!(strays, vec![203, 204]);
        let mut members = plan.members.clone();
        members.sort_unstable();
        assert_eq!(members, vec![200, 201, 202, 203, 204]);
    }

    #[test]
    fn the_shell_as_leader_or_sharing_its_group_is_refused() {
        let refused = [entry(100, 1, 100), entry(200, 100, 100), entry(1, 0, 1)]
            .into_iter()
            .filter(|&leader| plan(&table(), leader, SHELL).is_none())
            .count();
        assert_eq!(refused, 3);
    }

    #[test]
    fn a_descendant_in_the_shells_group_is_never_signalled() {
        let mut table = table();
        table.push(entry(205, 200, 100));
        let plan = plan(&table, entry(200, 100, 200), SHELL).expect("an agent tree");
        assert_eq!(plan.strays.iter().filter(|&&p| p == 205).count(), 0);
        assert_eq!(plan.members.iter().filter(|&&p| p == 205).count(), 0);
        assert_eq!(plan.members.len(), 5);
    }

    fn born(pid: u32, ppid: u32, began: u64) -> ProcessEntry {
        ProcessEntry {
            began,
            ..entry(pid, ppid, pid)
        }
    }

    /// The agent is 200, begun at 50 by the shell 100.
    fn chosen(table: &[ProcessEntry], orphans_until: Option<u64>) -> Vec<u32> {
        let listed: Vec<u32> = table.iter().map(|e| e.pid).collect();
        of_the_agent(table, &listed, (200, 50), orphans_until)
            .iter()
            .map(|&(pid, _)| pid)
            .collect()
    }

    #[test]
    fn the_shell_and_what_it_started_before_stay() {
        let table = [
            born(100, 9, 10),
            born(150, 100, 20),
            born(200, 100, 50),
            // Begun by the older server after the agent.
            born(151, 150, 80),
            // Begun by the shell after the agent.
            born(160, 100, 80),
            // A server of before the agent whose own parent is gone, and its worker.
            born(170, 999, 30),
            born(171, 170, 80),
        ];
        assert_eq!(chosen(&table, None), vec![200]);
    }

    #[test]
    fn the_agents_child_grandchild_and_orphan_are_its_own() {
        let table = [
            born(100, 9, 10),
            born(200, 100, 50),
            born(201, 200, 60),
            born(202, 201, 70),
            born(203, 999, 65),
            born(204, 203, 75),
        ];
        assert_eq!(chosen(&table, None), vec![200, 201, 202, 203, 204]);
        // Only what is listed.
        assert_eq!(
            of_the_agent(&table, &[202], (200, 50), None),
            vec![(202, 70)]
        );
        // The agent is gone from the table: its children still say its number.
        assert_eq!(chosen(&table[2..], None), vec![201, 202, 203, 204]);
    }

    #[test]
    fn a_parents_number_given_to_a_younger_process_breaks_the_chain() {
        // 201 was begun by a process gone since, whose number the shell's later child has.
        let table = [
            born(100, 9, 10),
            born(200, 100, 50),
            born(201, 300, 55),
            born(300, 100, 90),
        ];
        assert_eq!(chosen(&table, None), vec![200, 201]);
        // Two that say each other to be the parent end the walk.
        let table = [born(400, 401, 60), born(401, 400, 60)];
        assert_eq!(chosen(&table, None), Vec::<u32>::new());
    }

    #[test]
    fn a_number_the_agent_had_and_another_has_now_links_nothing_to_it() {
        // The agent is gone and the shell's later child has its number, with a child and a grandchild of its own.
        let table = [
            born(100, 9, 10),
            born(200, 100, 70),
            born(201, 200, 80),
            born(202, 201, 90),
            // Begun by the agent, before its number was given again.
            born(203, 200, 60),
        ];
        assert_eq!(chosen(&table, None), vec![203]);
    }

    #[test]
    fn an_orphan_begun_after_the_agents_last_exit_stays() {
        let table = [
            born(100, 9, 10),
            born(201, 200, 150),
            born(203, 999, 65),
            // Its parent is the orphan, begun in time.
            born(204, 203, 150),
            born(205, 999, 101),
            born(206, 999, 100),
        ];
        assert_eq!(chosen(&table, Some(100)), vec![201, 203, 204, 206]);
    }

    #[test]
    fn a_number_that_is_no_process_is_never_signalled() {
        for number in [0, 1, u32::MAX] {
            // Checked first: with the guard broken, the calls below would reach every process of the person.
            assert_eq!(signalable(number), None, "{number}");
            let error = kill_hard(number).expect_err("no process");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{number}");
            for leader in [entry(number, 100, 200), entry(200, 100, number)] {
                assert_eq!(plan(&table(), leader, SHELL), None, "{leader:?}");
            }
        }
    }

    #[cfg(unix)]
    /// No system gives a process a number this high: it stands for a shell and is nobody's.
    const NOBODYS: ProcessEntry = ProcessEntry {
        pid: 1_000_000_000,
        ppid: 1,
        pgid: 1_000_000_000,
        began: 0,
    };

    #[cfg(unix)]
    /// Starts `script` in a group of its own. It writes a line once it is ready to be asked.
    fn in_a_group(script: &str) -> Ended {
        let mut child = Ended(
            Command::new("/bin/sh")
                .args(["-c", script])
                .stdout(Stdio::piped())
                .process_group(0)
                .spawn()
                .expect("sh"),
        );
        let mut stdout = child.0.stdout.take().expect("stdout");
        stdout.read_exact(&mut [0]).expect("ready");
        child
    }

    #[cfg(unix)]
    /// Ends `script` as an agent is ended: how it went, and how long it took.
    fn end_one(script: &str, grace: Duration) -> (ExitStatus, Duration) {
        let mut child = in_a_group(script);
        let pid = child.0.id();
        let leader = entry(pid, std::process::id(), pid);
        let plan = plan(&[NOBODYS, leader], leader, NOBODYS);
        // Checked first: nothing but the child may be signalled.
        let only_the_child = StopPlan {
            group: pid,
            strays: vec![],
            members: vec![pid],
        };
        assert_eq!(plan, Some(only_the_child));
        // One that nobody collected counts as alive.
        let collector = thread::spawn(move || child.0.wait());
        let start = Instant::now();
        let told = RefCell::new(Vec::new());
        end(&plan.expect("a plan"), grace, &|said| {
            told.borrow_mut().push(said)
        });
        let took = start.elapsed();
        assert_eq!(told.into_inner(), Vec::<String>::new());
        (collector.join().expect("thread").expect("wait"), took)
    }

    #[cfg(unix)]
    #[test]
    fn one_that_ends_when_asked_is_only_asked() {
        let (status, _) = end_one("echo; exec /bin/sleep 30", Duration::from_secs(5));
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    }

    #[cfg(unix)]
    #[test]
    fn one_that_ignores_the_request_is_ended_after_the_grace() {
        let grace = Duration::from_millis(200);
        let (status, took) = end_one("trap '' TERM; echo; exec /bin/sleep 30", grace);
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        assert!(took >= grace, "{took:?}");
    }

    #[cfg(unix)]
    #[test]
    fn one_that_left_the_group_is_ended_too() {
        let ready = "echo; exec /bin/sleep 30";
        let (mut agent, mut stray) = (in_a_group(ready), in_a_group(ready));
        let (pid, left) = (agent.0.id(), stray.0.id());
        let leader = entry(pid, std::process::id(), pid);
        // The table says that the agent started it.
        let plan =
            plan(&[NOBODYS, leader, entry(left, pid, left)], leader, NOBODYS).expect("a plan");
        // Checked first: nothing but the two may be signalled.
        assert_eq!((plan.group, &plan.strays), (pid, &vec![left]));
        assert!(plan
            .members
            .iter()
            .all(|&member| [pid, left].contains(&member)));
        let collector = thread::spawn(move || (agent.0.wait(), stray.0.wait()));
        end(&plan, Duration::from_secs(5), &|_| {});
        let (agent, stray) = collector.join().expect("thread");
        assert_eq!(agent.expect("wait").signal(), Some(libc::SIGTERM));
        assert_eq!(stray.expect("wait").signal(), Some(libc::SIGTERM));
    }

    #[cfg(unix)]
    #[test]
    fn killing_one_that_is_running_ends_it() {
        let mut child = Ended(Command::new("/bin/sleep").arg("5").spawn().expect("sleep"));
        kill_hard(child.0.id()).expect("kill");
        let status = child.0.wait().expect("wait");
        assert_eq!(status.signal(), Some(libc::SIGKILL));
    }
}
