//! Agents in front of a session: which programs count, what they weigh, and stopping them without the shell.

use crate::place::{self, ProcessEntry};
use std::io;
use std::thread;
use std::time::{Duration, Instant};

/// Programs that count as agents, by the name `place::process_name` gives them.
pub const AGENTS: [&str; 2] = ["claude", "codex"];
/// How long the agent's processes get to honour SIGTERM before the survivors are SIGKILLed.
pub const STOP_GRACE: Duration = Duration::from_secs(5);
/// How long SIGKILLed processes get to be reaped before the stop reports done anyway.
const KILL_SETTLE: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(50);

pub fn is_agent(name: &str) -> bool {
    AGENTS.contains(&name)
}

/// What a stop signals: the agent's process group, plus every descendant that left it for a group of its own.
#[derive(Debug, PartialEq)]
pub struct StopPlan {
    pub group: u32,
    pub strays: Vec<u32>,
    /// Every process expected gone afterwards: the leader and all its descendants.
    pub members: Vec<u32>,
}

/// Plans the stop of `leader`'s tree from one table snapshot. `None` when the leader is the shell or shares
/// its group: nothing in the plan may ever reach the shell's pid or group.
pub fn plan_stop(
    table: &[ProcessEntry],
    leader: ProcessEntry,
    shell: ProcessEntry,
) -> Option<StopPlan> {
    let unsafe_pid = |pid: u32| pid <= 1 || pid == shell.pid || pid == shell.pgid;
    if unsafe_pid(leader.pid) || unsafe_pid(leader.pgid) {
        return None;
    }
    let tree: Vec<ProcessEntry> = std::iter::once(leader)
        .chain(place::descendants(table, leader.pid))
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
    })
}

/// Summed physical footprint of `leader` and its descendants, in KiB; unreadable processes are skipped.
pub fn footprint_kib(table: &[ProcessEntry], leader: u32) -> u64 {
    std::iter::once(leader)
        .chain(place::descendants(table, leader).iter().map(|e| e.pid))
        .filter_map(place::phys_footprint)
        .sum::<u64>()
        / 1024
}

/// SIGTERM to the plan, up to `STOP_GRACE` for every member to be gone, then SIGKILL to the survivors.
pub fn execute(plan: &StopPlan) {
    signal_plan(plan, libc::SIGTERM);
    if wait_gone(&plan.members, STOP_GRACE) {
        return;
    }
    signal_plan(plan, libc::SIGKILL);
    for &pid in &plan.members {
        signal(pid, libc::SIGKILL);
    }
    wait_gone(&plan.members, KILL_SETTLE);
}

fn signal_plan(plan: &StopPlan, sig: libc::c_int) {
    // SAFETY: plain syscall; `plan_stop` guarantees the group is neither the shell's nor init's.
    if unsafe { libc::killpg(system_pid(plan.group), sig) } == -1 {
        log_unless_gone(&format!("group {}", plan.group), sig);
    }
    for &pid in &plan.strays {
        signal(pid, sig);
    }
}

fn signal(pid: u32, sig: libc::c_int) {
    // SAFETY: plain syscall on a pid `plan_stop` took from the agent's own tree.
    if unsafe { libc::kill(system_pid(pid), sig) } == -1 {
        log_unless_gone(&format!("pid {pid}"), sig);
    }
}

/// The number as the system takes it. One that does not fit would be -1, every process: it becomes one of no process.
fn system_pid(pid: u32) -> libc::pid_t {
    libc::pid_t::try_from(pid).unwrap_or(libc::pid_t::MAX)
}

fn log_unless_gone(target: &str, sig: libc::c_int) {
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(libc::ESRCH) {
        crate::daemon_log!("cannot send signal {sig} to {target}: {error}");
    }
}

fn wait_gone(pids: &[u32], within: Duration) -> bool {
    let start = Instant::now();
    loop {
        if !pids.iter().any(|&pid| alive(pid)) {
            return true;
        }
        if start.elapsed() >= within {
            return false;
        }
        thread::sleep(POLL);
    }
}

/// A zombie still counts: its parent has not reaped it yet.
fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks existence and permission.
    unsafe {
        libc::kill(system_pid(pid), 0) == 0
            || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pid: u32, ppid: u32, pgid: u32) -> ProcessEntry {
        ProcessEntry { pid, ppid, pgid }
    }

    const SHELL: ProcessEntry = ProcessEntry {
        pid: 100,
        ppid: 1,
        pgid: 100,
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
        let plan = plan_stop(&table(), entry(200, 100, 200), SHELL).expect("an agent tree");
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
            .filter(|&leader| plan_stop(&table(), leader, SHELL).is_none())
            .count();
        assert_eq!(refused, 3);
    }

    #[test]
    fn a_descendant_in_the_shells_group_is_never_signalled() {
        let mut table = table();
        table.push(entry(205, 200, 100));
        let plan = plan_stop(&table, entry(200, 100, 200), SHELL).expect("an agent tree");
        assert_eq!(plan.strays.iter().filter(|&&p| p == 205).count(), 0);
        assert_eq!(plan.members.iter().filter(|&&p| p == 205).count(), 0);
        assert_eq!(plan.members.len(), 5);
    }

    #[test]
    fn only_claude_and_codex_are_agents() {
        let agents = ["claude", "codex", "zsh", "claude-code", "vim", ""]
            .into_iter()
            .filter(|name| is_agent(name))
            .count();
        assert_eq!(agents, 2);
    }
}
