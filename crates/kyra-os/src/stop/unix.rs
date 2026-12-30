//! SIGTERM to a plan, then SIGKILL to the survivors.

use super::StopPlan;
use crate::pid::signalable;
use crate::processes::exists;
use std::io;
use std::thread;
use std::time::{Duration, Instant};

/// How long SIGKILLed processes get to be reaped before the stop reports done anyway.
const KILL_SETTLE: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(50);

pub(super) fn end(plan: &StopPlan, grace: Duration, tell: &dyn Fn(String)) {
    signal_plan(plan, libc::SIGTERM, tell);
    if wait_gone(&plan.members, grace) {
        return;
    }
    signal_plan(plan, libc::SIGKILL, tell);
    for &pid in &plan.members {
        signal(pid, libc::SIGKILL, tell);
    }
    wait_gone(&plan.members, KILL_SETTLE);
}

fn signal_plan(plan: &StopPlan, sig: libc::c_int, tell: &dyn Fn(String)) {
    // `plan` guarantees the group is neither the shell's nor init's.
    if let Some(group) = signalable(plan.group) {
        // SAFETY: plain syscall on one group.
        if unsafe { libc::killpg(group, sig) } == -1 {
            tell_unless_gone(&format!("group {group}"), sig, tell);
        }
    }
    for &pid in &plan.strays {
        signal(pid, sig, tell);
    }
}

fn signal(pid: u32, sig: libc::c_int, tell: &dyn Fn(String)) {
    let Some(pid) = signalable(pid) else {
        return;
    };
    // SAFETY: plain syscall on a pid `plan` took from the agent's own tree.
    if unsafe { libc::kill(pid, sig) } == -1 {
        tell_unless_gone(&format!("pid {pid}"), sig, tell);
    }
}

fn tell_unless_gone(target: &str, sig: libc::c_int, tell: &dyn Fn(String)) {
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(libc::ESRCH) {
        tell(format!("cannot send signal {sig} to {target}: {error}"));
    }
}

fn wait_gone(pids: &[u32], within: Duration) -> bool {
    let start = Instant::now();
    loop {
        // A zombie still counts: its parent has not reaped it yet.
        if !pids.iter().any(|&pid| exists(pid)) {
            return true;
        }
        if start.elapsed() >= within {
            return false;
        }
        thread::sleep(POLL);
    }
}

pub(super) fn kill_hard(pid: u32) -> io::Result<()> {
    let pid = signalable(pid).ok_or(io::ErrorKind::InvalidInput)?;
    // SAFETY: plain syscall on one process.
    let rc = unsafe { libc::kill(pid, libc::SIGKILL) };
    sigkill_outcome(rc, io::Error::last_os_error())
}

/// Result of a `kill(pid, SIGKILL)` call: `error` is its errno, read right after the call.
/// ESRCH means the process is already gone, which is what the caller wanted.
fn sigkill_outcome(rc: libc::c_int, error: io::Error) -> io::Result<()> {
    if rc != -1 || error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(());
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn killing_a_process_that_just_ended_is_not_an_error() {
        let gone = || io::Error::from_raw_os_error(libc::ESRCH);
        let denied = || io::Error::from_raw_os_error(libc::EPERM);
        sigkill_outcome(-1, gone()).expect("ESRCH means it is already gone");
        assert!(
            sigkill_outcome(-1, denied()).is_err(),
            "EPERM is a real failure"
        );
        // A signal that went through ignores whatever errno was left behind.
        sigkill_outcome(0, denied()).expect("rc 0 is success");
    }
}
