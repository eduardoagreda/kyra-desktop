//! What `macos.rs` reads from macOS's `libproc`, read from `/proc`.

use super::{basename, ProcessEntry};
#[cfg(target_os = "linux")]
use std::{fs, path::PathBuf};

/// What the kernel adds to the folder of a process once the folder is gone.
#[cfg(target_os = "linux")]
const DELETED: &str = " (deleted)";

#[cfg(target_os = "linux")]
pub(super) fn process_cwd(pid: u32) -> Option<PathBuf> {
    let folder = fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
    let is_gone = folder.to_string_lossy().ends_with(DELETED) && !folder.exists();
    (!is_gone).then_some(folder)
}

/// argv[0]'s basename, as on macOS. A process without arguments, or that hides them, has the kernel's short name.
#[cfg(target_os = "linux")]
pub(super) fn process_name(pid: u32) -> Option<String> {
    let argv = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    name_from_cmdline(&argv).or_else(|| {
        let comm = fs::read(format!("/proc/{pid}/comm")).ok()?;
        basename(comm.trim_ascii_end())
    })
}

/// Every process the kernel lists, read once; a process that vanishes mid-read is left out.
#[cfg(target_os = "linux")]
pub(super) fn process_table() -> Vec<ProcessEntry> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return vec![];
    };
    entries
        .filter_map(|entry| {
            let pid = entry.ok()?.file_name().to_str()?.parse().ok()?;
            entry_from_stat(pid, &fs::read(format!("/proc/{pid}/stat")).ok()?)
        })
        .collect()
}

/// Memory of `pid` in bytes, with what it shares split among those that share it, so that adding up a process tree
/// counts nothing twice. Resident memory where the kernel does not say the rest.
#[cfg(target_os = "linux")]
pub(super) fn phys_footprint(pid: u32) -> Option<u64> {
    let read = |file: &str| fs::read_to_string(format!("/proc/{pid}/{file}")).ok();
    let shared = read("smaps_rollup").and_then(|text| kib_of(&text, &["Pss:", "SwapPss:"]));
    let kib = shared.or_else(|| kib_of(&read("status")?, &["VmRSS:", "VmSwap:"]))?;
    Some(kib * 1024)
}

/// argv[0]'s basename from `/proc/<pid>/cmdline`: every argument followed by a nul.
fn name_from_cmdline(argv: &[u8]) -> Option<String> {
    basename(argv.split(|&b| b == 0).next()?)
}

/// `/proc/<pid>/stat`: `pid (name) state ppid pgid …`. The name may hold blanks and parentheses, so it ends at the
/// last one.
fn entry_from_stat(pid: u32, stat: &[u8]) -> Option<ProcessEntry> {
    let end = stat.iter().rposition(|&b| b == b')')?;
    let rest = std::str::from_utf8(&stat[end + 1..]).ok()?;
    let mut fields = rest.split_ascii_whitespace().skip(1);
    // The kernel says -1 for the group of a process that is all but gone: 0 here, which no one signals either.
    let mut number = || {
        let number: i32 = fields.next()?.parse().ok()?;
        Some(number.max(0).unsigned_abs())
    };
    Some(ProcessEntry {
        pid,
        ppid: number()?,
        pgid: number()?,
        began: 0,
    })
}

/// The sum of the lines `names` starts, in KiB; `None` without the first one.
fn kib_of(text: &str, names: &[&str]) -> Option<u64> {
    let value = |name: &str| -> Option<u64> {
        let line = text.lines().find_map(|line| line.strip_prefix(name))?;
        line.split_ascii_whitespace().next()?.parse().ok()
    };
    let first = value(names.first()?)?;
    Some(
        first
            + names[1..]
                .iter()
                .filter_map(|name| value(name))
                .sum::<u64>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_argv0s_basename_or_none_without_arguments() {
        let name = |argv: &[u8]| name_from_cmdline(argv);
        assert_eq!(
            name(b"/u/.local/bin/claude\0--resume\0").as_deref(),
            Some("claude")
        );
        assert_eq!(name(b"codex\0").as_deref(), Some("codex"));
        assert_eq!(name(b""), None);
    }

    #[test]
    fn a_name_with_parentheses_does_not_move_the_parent_and_the_group() {
        let entry = entry_from_stat(7, b"7 (a) S 9 (b c)) S 3 5 5 0 -1").unwrap();
        assert_eq!((entry.pid, entry.ppid, entry.pgid), (7, 3, 5));
        assert_eq!(entry_from_stat(7, b"7 (a) S 3"), None);
        assert_eq!(entry_from_stat(7, b""), None);
    }

    #[test]
    fn a_parent_and_a_group_of_minus_one_keep_the_row_with_zero() {
        let entry = entry_from_stat(7, b"7 (a) Z -1 -1 0").unwrap();
        assert_eq!((entry.pid, entry.ppid, entry.pgid), (7, 0, 0));
    }

    #[test]
    fn memory_adds_what_was_swapped_out() {
        let rollup =
            "55d0-7ffc ---p 0 00:00 0 [rollup]\nRss: 900 kB\nPss: 400 kB\nSwapPss: 20 kB\n";
        assert_eq!(kib_of(rollup, &["Pss:", "SwapPss:"]), Some(420));
        assert_eq!(kib_of("Pss: 400 kB\n", &["Pss:", "SwapPss:"]), Some(400));
        assert_eq!(kib_of("SwapPss: 20 kB\n", &["Pss:", "SwapPss:"]), None);
    }
}
