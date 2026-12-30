//! Which numbers name a process that can be signalled.

/// `pid` as the system takes it, if it names one process. 0, 1 and what does not fit would reach the caller's own
/// group, the system's first process or every process.
pub(crate) fn signalable(pid: u32) -> Option<i32> {
    i32::try_from(pid).ok().filter(|&pid| pid > 1)
}
