//! Agents in front of a session: which programs count, what they weigh, and how long they get to end.

use crate::place::{self, ProcessEntry};
use std::time::Duration;

/// Programs that count as agents, by the name `place::process_name` gives them.
pub const AGENTS: [&str; 2] = ["claude", "codex"];
/// How long the agent's processes get to honour SIGTERM before the survivors are SIGKILLed.
pub const STOP_GRACE: Duration = Duration::from_secs(5);

pub fn is_agent(name: &str) -> bool {
    AGENTS.contains(&name)
}

/// Summed physical footprint of `leader` and its descendants, in KiB; unreadable processes are skipped.
pub fn footprint_kib(table: &[ProcessEntry], leader: u32) -> u64 {
    std::iter::once(leader)
        .chain(place::descendants(table, leader).iter().map(|e| e.pid))
        .filter_map(place::phys_footprint)
        .sum::<u64>()
        / 1024
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_and_codex_are_agents() {
        let agents = ["claude", "codex", "zsh", "claude-code", "vim", ""]
            .into_iter()
            .filter(|name| is_agent(name))
            .count();
        assert_eq!(agents, 2);
    }
}
