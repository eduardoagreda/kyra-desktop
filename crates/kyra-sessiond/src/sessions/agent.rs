//! Agents in front of a session: which programs count, which one is in front where the system does not say, and how
//! long they get to end.

use std::iter::successors;
use std::time::Duration;

/// Programs that count as agents, by the name `place::process_name` gives them.
pub const AGENTS: [&str; 2] = ["claude", "codex"];
/// How long the agent's processes get to honour SIGTERM before the survivors are SIGKILLed.
pub const STOP_GRACE: Duration = Duration::from_secs(5);

pub fn is_agent(name: &str) -> bool {
    AGENTS.contains(&name)
}

/// A process of a lane, on a system with no program in front of a terminal.
#[derive(Debug, Clone)]
pub struct Member {
    pub pid: u32,
    pub ppid: u32,
    /// When it began, to compare two of them.
    pub began: u64,
    /// Its program's name, without the ending of its file.
    pub name: String,
    /// Its command line, whole; empty when it is not needed or cannot be read.
    pub line: String,
}

/// The agent a program is: by its name, or, for one that Node runs, by the script of the agent's package.
pub(crate) fn agent_of(name: &str, line: &str) -> Option<&'static str> {
    if let Some(agent) = AGENTS
        .into_iter()
        .find(|agent| name.eq_ignore_ascii_case(agent))
    {
        return Some(agent);
    }
    if !name.eq_ignore_ascii_case("node") {
        return None;
    }
    let script = script_of(line)?.replace('\\', "/");
    [
        ("/@anthropic-ai/claude-code/cli.js", "claude"),
        ("/@openai/codex/bin/codex.js", "codex"),
    ]
    .into_iter()
    .find_map(|(path, agent)| script.ends_with(path).then_some(agent))
}

/// The script that the command line of a Node runs: its first argument that is no flag nor a flag's value. None when
/// the line only checks a script, or runs what is written in it or typed to it.
fn script_of(line: &str) -> Option<String> {
    let mut arguments = arguments(line).into_iter().skip(1);
    while let Some(argument) = arguments.next() {
        let flag = argument.split('=').next().unwrap_or_default();
        match flag {
            "-" | "-c" | "--check" | "-e" | "--eval" | "-p" | "--print" => return None,
            "-r"
            | "--require"
            | "--import"
            | "--loader"
            | "--experimental-loader"
            | "-C"
            | "--conditions"
            | "--env-file"
            | "--env-file-if-exists"
            | "--input-type"
            | "--title"
            | "--openssl-config"
            | "--icu-data-dir"
            | "--redirect-warnings"
            | "--diagnostic-dir"
            | "--disable-warning"
            | "--trace-event-categories"
                if flag == argument =>
            {
                arguments.next();
            }
            _ if argument.starts_with('-') => {}
            _ => return Some(argument),
        }
    }
    None
}

/// A command line cut as Windows programs cut theirs: at blanks outside quotes. Backslashes are themselves, except
/// before a quote, where two are one and an odd one makes the quote itself.
fn arguments(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut word: Option<String> = None;
    let (mut quoted, mut slashes) = (false, 0);
    for c in line.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        let before = std::mem::take(&mut slashes);
        let kept = if c == '"' { before / 2 } else { before };
        if before > 0 {
            word.get_or_insert_default()
                .extend(std::iter::repeat_n('\\', kept));
        }
        match c {
            '"' => {
                let word = word.get_or_insert_default();
                if before % 2 == 1 {
                    word.push('"');
                } else {
                    quoted = !quoted;
                }
            }
            ' ' | '\t' if !quoted => found.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    if slashes > 0 {
        word.get_or_insert_default()
            .extend(std::iter::repeat_n('\\', slashes));
    }
    found.extend(word);
    found
}

/// The parents of `of` as far as `members` has them, nearest first. One younger than its child is not its parent: the
/// number was given again.
fn above<'a>(members: &'a [Member], of: &'a Member) -> impl Iterator<Item = &'a Member> {
    let parent = move |child: &'a Member| {
        members
            .iter()
            .find(|m| m.pid == child.ppid && m.began <= child.began)
    };
    // No chain is longer than the list, unless two say each other to be the parent.
    successors(parent(of), move |&child| parent(child)).take(members.len())
}

/// The agent closest to the shell among `members`, as its number and name. One below another agent is that one's, so
/// an agent of two processes counts once. Of several apart, the fewest steps from the shell win where every chain of
/// parents reaches it; else the oldest, since Git Bash leaves its programs without a parent in the list.
pub fn agent_among(shell: u32, members: &[Member]) -> Option<(u32, &'static str)> {
    let agent = |m: &Member| agent_of(&m.name, &m.line);
    let top: Vec<(&Member, &str)> = members
        .iter()
        .filter_map(|m| Some((m, agent(m)?)))
        .filter(|&(m, _)| above(members, m).all(|parent| agent(parent).is_none()))
        .collect();
    let steps = |m: &Member| {
        if m.pid == shell {
            return Some(0);
        }
        let at = above(members, m).position(|parent| parent.pid == shell);
        at.map(|at| at + 1)
    };
    let every_chain = top.iter().all(|&(m, _)| steps(m).is_some());
    top.iter()
        .min_by_key(|&&(m, _)| (steps(m).filter(|_| every_chain), m.began))
        .map(|&(m, name)| (m.pid, name))
}

/// What is in front of the lane whose shell is `shell`: the agent; with none, the newest of its programs; with none of
/// those, the shell. Git's `bash.exe` starts the real one as its child, under the same name: that is still the shell.
/// The console's own host is nobody's program.
pub fn front_among(shell: u32, members: &[Member]) -> u32 {
    if let Some((agent, _)) = agent_among(shell, members) {
        return agent;
    }
    let own = members.iter().find(|m| m.pid == shell);
    let is_shells =
        |m: &Member| m.ppid == shell && own.is_some_and(|o| o.name.eq_ignore_ascii_case(&m.name));
    members
        .iter()
        .filter(|m| m.pid != shell && !is_shells(m) && !m.name.eq_ignore_ascii_case("conhost"))
        .max_by_key(|m| m.began)
        .map_or(shell, |m| m.pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(pid: u32, ppid: u32, began: u64, name: &str, line: &str) -> Member {
        Member {
            pid,
            ppid,
            began,
            name: name.into(),
            line: line.into(),
        }
    }

    const CODEX_JS: &str = r#""C:\Program Files\nodejs\node.exe" C:\npm\prefix/node_modules/@openai/codex/bin/codex.js"#;

    /// The shell of Git Bash as the trial listed it: the launcher.
    const SHELL: u32 = 1724;

    /// Git Bash: the launcher, the real shell below it, and then a chain that breaks.
    fn git_bash(rest: &[Member]) -> Vec<Member> {
        let mut members = vec![
            member(SHELL, 8724, 10, "bash", ""),
            member(6188, SHELL, 11, "bash", ""),
        ];
        members.extend_from_slice(rest);
        members
    }

    #[test]
    fn only_claude_and_codex_are_agents() {
        let agents = ["claude", "codex", "zsh", "claude-code", "vim", ""]
            .into_iter()
            .filter(|name| is_agent(name))
            .count();
        assert_eq!(agents, 2);
    }

    #[test]
    fn claude_under_a_script_of_git_bash_is_the_agent() {
        let members = git_bash(&[
            member(9524, 9752, 20, "sh", ""),
            member(4012, 9524, 21, "claude", ""),
        ]);
        assert_eq!(agent_among(SHELL, &members), Some((4012, "claude")));
        assert_eq!(front_among(SHELL, &members), 4012);
    }

    #[test]
    fn codex_through_node_counts_once_and_what_it_starts_is_not_in_front() {
        let members = git_bash(&[
            member(6236, 6440, 20, "sh", ""),
            member(2164, 6236, 21, "node", CODEX_JS),
            member(9176, 2164, 22, "codex", ""),
            member(5404, 9176, 30, "git", ""),
            member(3424, 5404, 31, "conhost", ""),
        ]);
        assert_eq!(agent_among(SHELL, &members), Some((2164, "codex")));
        assert_eq!(front_among(SHELL, &members), 2164);
        // In PowerShell the chain is whole.
        let members = [
            member(3360, 1308, 10, "pwsh", ""),
            member(7320, 3360, 20, "node", CODEX_JS),
            member(9660, 7320, 21, "codex", ""),
        ];
        assert_eq!(agent_among(3360, &members), Some((7320, "codex")));
    }

    #[test]
    fn a_script_named_as_an_agent_is_no_agent() {
        let line = r#""C:\Program Files\Git\usr\bin\sh.exe" /c/npm/prefix/claude"#;
        let members = git_bash(&[member(9524, 9752, 20, "sh", line)]);
        assert_eq!(agent_among(SHELL, &members), None);
        assert_eq!(agent_of("node", "node server.js claude"), None);
        let installed = r"node C:\n\node_modules\@anthropic-ai\claude-code\cli.js";
        assert_eq!(agent_of("node", installed), Some("claude"));
        assert_eq!(agent_of("Claude", ""), Some("claude"));
    }

    #[test]
    fn a_node_is_the_agent_only_when_it_runs_the_agents_script() {
        const CODEX: &str = r"C:\Users\José Pérez\npm\node_modules\@openai\codex\bin\codex.js";
        for (line, agent) in [
            (format!(r#"node "{CODEX}""#), Some("codex")),
            (
                format!(r#""C:\Program Files\nodejs\node.exe"  --no-warnings "{CODEX}" -c"#),
                Some("codex"),
            ),
            (
                format!(r#"node -r "C:\x y\hook.js" "{CODEX}""#),
                Some("codex"),
            ),
            (format!(r#"node --check "{CODEX}""#), None),
            (format!(r#"node -c "{CODEX}""#), None),
            (format!(r#"node -e "0" "{CODEX}""#), None),
            // A lone `-` reads the program from what is typed: what follows is that program's own.
            (format!(r#"node - "{CODEX}""#), None),
            (format!(r#"node C:\lint\eslint.js "{CODEX}""#), None),
            (format!(r#"node "C:\lint dir\eslint.js" "{CODEX}""#), None),
            (format!(r#"node "{CODEX}.map""#), None),
        ] {
            assert_eq!(agent_of("node", &line), agent, "{line}");
        }
    }

    #[test]
    fn the_value_of_a_flag_of_node_is_not_taken_for_its_script() {
        const CLI: &str = r"C:\n\node_modules\@anthropic-ai\claude-code\cli.js";
        for flag in [
            "--env-file",
            "--env-file-if-exists",
            "--input-type",
            "--title",
            "--openssl-config",
            "--icu-data-dir",
            "--redirect-warnings",
            "--diagnostic-dir",
            "--disable-warning",
            "--trace-event-categories",
        ] {
            for line in [
                format!("node {flag} value {CLI}"),
                format!("node {flag}=value {CLI}"),
            ] {
                assert_eq!(agent_of("node", &line), Some("claude"), "{line}");
            }
        }
    }

    #[test]
    fn of_two_agents_apart_the_nearest_wins_and_without_chains_the_oldest() {
        let shell = member(1, 9, 1, "pwsh", "");
        let nearer = member(3, 1, 40, "codex", "");
        let between = member(4, 1, 10, "cmd", "");
        let farther = member(5, 4, 20, "claude", "");
        let members = [shell.clone(), nearer, between.clone(), farther.clone()];
        assert_eq!(agent_among(1, &members), Some((3, "codex")));
        // One whose chain breaks: then the chains decide nothing.
        let orphan = member(6, 999, 30, "codex", "");
        let members = [shell, farther, orphan, between];
        assert_eq!(agent_among(1, &members), Some((5, "claude")));
    }

    #[test]
    fn a_parents_number_given_again_is_no_parent() {
        // 7 began after what says it is its child.
        let members = [
            member(1, 9, 1, "pwsh", ""),
            member(7, 1, 30, "claude", ""),
            member(8, 7, 20, "codex", ""),
        ];
        assert_eq!(agent_among(1, &members), Some((8, "codex")));
    }

    #[test]
    fn with_no_agent_the_newest_program_is_in_front_and_a_bare_shell_is_itself() {
        assert_eq!(front_among(SHELL, &git_bash(&[])), SHELL);
        let members = git_bash(&[
            member(20, 999, 20, "vim", ""),
            member(21, 20, 30, "git", ""),
            member(22, 21, 40, "conhost", ""),
        ]);
        assert_eq!(front_among(SHELL, &members), 21);
        // A lane opened for an agent has it where the shell would be.
        let members = [member(5, 1, 10, "claude", "")];
        assert_eq!(front_among(5, &members), 5);
    }
}
