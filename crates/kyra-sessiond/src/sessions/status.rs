//! What programs say they are doing, read from terminal output: the Program Status Protocol, OSC 7501
//! (<https://iterm2.com/documentation-escape-codes.html>). Pure; messages and titles are never kept.

use kyra_protocol::{AgentNeed, AgentState, AgentStatus};
use std::collections::HashMap;

/// What a program sends to ask whether the terminal reads its reports, and the same bytes back for yes.
pub const ANSWER: &[u8] = b"\x1b]7501;?\x1b\\";

/// Longest accepted sequence; a longer one is discarded whole.
const MAX_SEQUENCE: usize = 4096;
const MAX_RECORDS: usize = 256;
const MAX_ID: usize = 128;
const PREFIX: &[u8] = b"7501;";

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

/// Finds the bodies of the OSC sequences that begin with `prefix` in output that arrives in pieces cut anywhere.
pub(crate) struct Scanner {
    prefix: &'static [u8],
    at: At,
    body: Vec<u8>,
}

impl Default for Scanner {
    fn default() -> Self {
        Self::new(PREFIX)
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum At {
    #[default]
    Text,
    Escape,
    /// Inside an OSC; `keep` until it turns out to be another one or too long.
    Osc {
        keep: bool,
    },
    OscEscape {
        keep: bool,
    },
}

impl Scanner {
    pub(crate) fn new(prefix: &'static [u8]) -> Self {
        Self {
            prefix,
            at: At::default(),
            body: Vec::new(),
        }
    }

    pub(crate) fn feed(&mut self, mut data: &[u8], mut found: impl FnMut(&[u8])) {
        while let Some((&byte, rest)) = data.split_first() {
            data = rest;
            self.at = match self.at {
                At::Text if byte == ESC => At::Escape,
                At::Text => {
                    // Nearly all output is text: go straight to the next escape.
                    let next = data.iter().position(|&b| b == ESC).unwrap_or(data.len());
                    data = &data[next..];
                    At::Text
                }
                At::Escape => self.after_escape(byte),
                At::Osc { keep } => match byte {
                    BEL => self.end(keep, &mut found),
                    ESC => At::OscEscape { keep },
                    CAN | SUB => At::Text,
                    _ => At::Osc {
                        keep: keep && self.push(byte),
                    },
                },
                At::OscEscape { keep } if byte == b'\\' => self.end(keep, &mut found),
                // Any other escape cancels the sequence and starts its own.
                At::OscEscape { .. } => self.after_escape(byte),
            };
        }
    }

    fn after_escape(&mut self, byte: u8) -> At {
        self.body.clear();
        match byte {
            b']' => At::Osc { keep: true },
            ESC => At::Escape,
            _ => At::Text,
        }
    }

    /// False when the sequence is not ours or is too long.
    fn push(&mut self, byte: u8) -> bool {
        let at = self.body.len();
        if at >= MAX_SEQUENCE
            || self
                .prefix
                .get(at)
                .is_some_and(|&expected| expected != byte)
        {
            return false;
        }
        self.body.push(byte);
        true
    }

    fn end(&mut self, keep: bool, found: &mut impl FnMut(&[u8])) -> At {
        if let Some(body) = self.body.strip_prefix(self.prefix).filter(|_| keep) {
            found(body);
        }
        At::Text
    }
}

#[derive(Debug, PartialEq)]
enum Parsed {
    Query,
    Report {
        id: String,
        state: AgentState,
        need: Option<AgentNeed>,
    },
    Clear {
        id: String,
    },
}

fn parse(body: &[u8]) -> Option<Parsed> {
    if body == b"?" {
        return Some(Parsed::Query);
    }
    let (mut state, mut need, mut id) = (None, None, "");
    for pair in std::str::from_utf8(body).ok()?.split(':') {
        match pair.split_once('=') {
            Some(("state", value)) => state = Some(value),
            Some(("kind", value)) => need = need_of(value),
            Some(("id", value)) => id = value,
            _ => {}
        }
    }
    if id.len() > MAX_ID {
        return None;
    }
    let id = id.to_string();
    let state = match state? {
        "clear" => return Some(Parsed::Clear { id }),
        "idle" => AgentState::Idle,
        "working" => AgentState::Working,
        "done" => AgentState::Done,
        "error" => AgentState::Error,
        "blocked" => AgentState::Blocked,
        _ => return None,
    };
    let need = need.filter(|_| state == AgentState::Blocked);
    Some(Parsed::Report { id, state, need })
}

fn need_of(kind: &str) -> Option<AgentNeed> {
    match kind {
        "permission" => Some(AgentNeed::Permission),
        "question" => Some(AgentNeed::Question),
        "auth" => Some(AgentNeed::Auth),
        _ => None,
    }
}

type Record = (AgentState, Option<AgentNeed>);

/// What a piece of output held for the tracker.
pub struct Heard {
    asked: bool,
    reports: Vec<Parsed>,
}

impl Heard {
    /// Whether it held a report, which needs to be told who sent it.
    pub fn has_reports(&self) -> bool {
        !self.reports.is_empty()
    }
}

/// The status of the program in front of one session. `Owner` is what tells one program from another.
#[derive(Default)]
pub struct StatusTracker<Owner = u32> {
    scanner: Scanner,
    /// By task id; the program as a whole is the empty one.
    records: HashMap<String, Record>,
    /// Leader of the foreground group that sent them: a program that died without a word says nothing of the next.
    owner: Option<Owner>,
    last: Option<Record>,
    change: u64,
    seen: u64,
}

impl<Owner: Copy + PartialEq> StatusTracker<Owner> {
    /// Reads `data` without asking anything of the system, for [`Self::take`].
    pub fn hear(&mut self, data: &[u8]) -> Heard {
        let mut heard = Heard {
            asked: false,
            reports: Vec::new(),
        };
        self.scanner.feed(data, |body| match parse(body) {
            Some(Parsed::Query) => heard.asked = true,
            Some(report) => heard.reports.push(report),
            None => {}
        });
        heard
    }

    /// Takes in what was heard, sent while `front` led the foreground. True when a program asked whether it is being
    /// read.
    pub fn take(&mut self, heard: Heard, front: Option<Owner>) -> bool {
        for message in heard.reports {
            match message {
                Parsed::Query => {}
                Parsed::Report { id, state, need } => {
                    self.own(front);
                    if self.records.len() < MAX_RECORDS || self.records.contains_key(&id) {
                        self.records.insert(id, (state, need));
                    }
                }
                Parsed::Clear { id } => {
                    self.own(front);
                    self.records.retain(|known, _| !is_under(known, &id));
                }
            }
            self.settle();
        }
        heard.asked
    }

    /// [`Self::hear`] and [`Self::take`] at once; `front` is asked only when there is a report, and once.
    #[cfg(test)]
    pub fn feed(&mut self, data: &[u8], front: impl FnOnce() -> Option<Owner>) -> bool {
        let heard = self.hear(data);
        let front = heard.has_reports().then(front).flatten();
        self.take(heard, front)
    }

    /// What the program led by `front` last said; `None` when it said nothing.
    pub fn status(&self, front: Option<Owner>) -> Option<AgentStatus> {
        let (state, need) = self
            .last
            .filter(|_| front.is_some() && front == self.owner)?;
        Some(AgentStatus {
            state,
            need,
            change: self.change,
            seen: self.seen >= self.change,
        })
    }

    /// The user saw the status numbered `change`; a later one stays unseen.
    pub fn see(&mut self, change: u64) {
        self.seen = self.seen.max(change.min(self.change));
    }

    fn own(&mut self, front: Option<Owner>) {
        if front != self.owner {
            self.owner = front;
            self.records.clear();
            self.last = None;
        }
    }

    fn settle(&mut self) {
        let now = self.summary();
        if now != self.last {
            self.last = now;
            self.change += 1;
        }
    }

    /// A task that waits for the user comes first; else what the program says of itself; else its most urgent task.
    fn summary(&self) -> Option<Record> {
        let urgent = self.records.values().copied().max_by_key(|&record| {
            let (state, need) = record;
            (urgency(state), need.is_some())
        })?;
        if urgent.0 == AgentState::Blocked {
            return Some(self.own_wait().unwrap_or(urgent));
        }
        Some(self.records.get("").copied().unwrap_or(urgent))
    }

    fn own_wait(&self) -> Option<Record> {
        let own = self.records.get("").copied();
        own.filter(|(state, _)| *state == AgentState::Blocked)
    }
}

fn is_under(id: &str, parent: &str) -> bool {
    let rest = id.strip_prefix(parent);
    parent.is_empty() || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn urgency(state: AgentState) -> u8 {
    match state {
        AgentState::Idle => 0,
        AgentState::Working => 1,
        AgentState::Done => 2,
        AgentState::Error => 3,
        AgentState::Blocked => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: Option<u32> = Some(7);

    fn report(body: &str) -> Vec<u8> {
        format!("\x1b]7501;{body}\x07").into_bytes()
    }

    fn after(bodies: &[&str]) -> StatusTracker {
        let mut tracker = StatusTracker::default();
        for body in bodies {
            tracker.feed(&report(body), || CLAUDE);
        }
        tracker
    }

    fn state(tracker: &StatusTracker) -> Option<Record> {
        tracker.status(CLAUDE).map(|s| (s.state, s.need))
    }

    #[test]
    fn a_report_is_read_however_the_output_is_cut() {
        let output = b"text \x1b[1mbold\x1b]0;title\x07\x1b]7501;state=blocked:app=claude-code:kind=permission:msg=dHJ1c3Q=\x1b\\more";
        for cut in 0..=output.len() {
            let mut tracker = StatusTracker::default();
            tracker.feed(&output[..cut], || CLAUDE);
            tracker.feed(&output[cut..], || CLAUDE);
            let expected = (AgentState::Blocked, Some(AgentNeed::Permission));
            assert_eq!(state(&tracker), Some(expected), "cut at {cut}");
        }
    }

    #[test]
    fn only_the_question_asks_for_an_answer() {
        let mut tracker = StatusTracker::default();
        assert!(tracker.feed(ANSWER, || CLAUDE));
        assert!(!tracker.feed(&report("state=working"), || CLAUDE));
        assert!(!tracker.feed(b"7501;? and \x1b]75;?\x07", || CLAUDE));
    }

    #[test]
    fn what_is_not_a_valid_report_changes_nothing() {
        let long = format!("state=done:msg={}", "a".repeat(MAX_SEQUENCE));
        for body in [
            "",
            "state=",
            "state=dancing",
            "kind=permission",
            "garbage",
            &long,
        ] {
            let tracker = after(&["state=working", body]);
            let kept = Some((AgentState::Working, None));
            assert_eq!(state(&tracker), kept, "{:.40}", body);
        }
        let mut cancelled = after(&["state=working"]);
        cancelled.feed(
            b"\x1b]7501;state=done\x18\x1b]7501;state=error\x1b[m\x07",
            || CLAUDE,
        );
        assert_eq!(state(&cancelled), Some((AgentState::Working, None)));
    }

    #[test]
    fn a_waiting_task_comes_before_the_program_and_the_program_before_its_other_tasks() {
        let working = after(&["state=working", "state=done:id=a", "state=error:id=b"]);
        assert_eq!(state(&working), Some((AgentState::Working, None)));
        let waiting = after(&["state=working", "state=blocked:kind=question:id=a"]);
        let question = (AgentState::Blocked, Some(AgentNeed::Question));
        assert_eq!(state(&waiting), Some(question));
        let tasks = after(&["state=working:id=a", "state=done:id=b"]);
        assert_eq!(state(&tasks), Some((AgentState::Done, None)));
    }

    #[test]
    fn clearing_takes_a_task_and_those_under_it_or_everything() {
        let tasks = [
            "state=working:id=a",
            "state=blocked:id=a/b",
            "state=idle:id=ab",
        ];
        let mut tracker = after(&tasks);
        tracker.feed(&report("state=clear:id=a"), || CLAUDE);
        assert_eq!(state(&tracker), Some((AgentState::Idle, None)));
        tracker.feed(&report("state=clear"), || CLAUDE);
        assert_eq!(tracker.status(CLAUDE), None);
    }

    #[test]
    fn a_status_belongs_to_the_program_that_sent_it() {
        let mut tracker = after(&["state=working", "state=blocked:id=a"]);
        assert_eq!(tracker.status(None), None, "back at the shell");
        assert_eq!(tracker.status(Some(8)), None, "another program in front");
        tracker.feed(&report("state=idle"), || Some(8));
        assert_eq!(
            tracker.status(Some(8)).map(|s| s.state),
            Some(AgentState::Idle)
        );
    }

    #[test]
    fn a_chunk_with_many_reports_asks_once_and_one_with_none_does_not() {
        let asks = std::cell::Cell::new(0);
        let front = || {
            asks.set(asks.get() + 1);
            CLAUDE
        };
        let mut tracker = StatusTracker::default();
        let quiet = [b"text \x1b]0;title\x07".as_slice(), ANSWER].concat();
        tracker.feed(&quiet, front);
        assert_eq!(asks.get(), 0);
        let many = [
            report("state=working"),
            report("state=done:id=a"),
            report("state=clear:id=a"),
        ];
        tracker.feed(&many.concat(), front);
        assert_eq!(asks.get(), 1);
        assert_eq!(state(&tracker), Some((AgentState::Working, None)));
    }

    #[test]
    fn a_number_given_again_is_not_who_sent_the_status() {
        let mut tracker = StatusTracker::default();
        tracker.feed(&report("state=working"), || Some((7, 100_u64)));
        assert!(tracker.status(Some((7, 100))).is_some());
        assert_eq!(tracker.status(Some((7, 200))), None);
    }

    #[test]
    fn a_status_is_seen_until_it_changes() {
        let mut tracker = after(&["state=working", "state=done"]);
        let done = tracker.status(CLAUDE).expect("status");
        assert!(!done.seen);
        tracker.see(done.change);
        tracker.feed(&report("state=done:msg=YQ"), || CLAUDE);
        assert!(
            tracker.status(CLAUDE).expect("status").seen,
            "the same again"
        );
        tracker.feed(&report("state=working"), || CLAUDE);
        tracker.feed(&report("state=done"), || CLAUDE);
        tracker.see(done.change);
        let again = tracker.status(CLAUDE).expect("status");
        assert!(!again.seen, "a turn that ended between two looks");
        tracker.see(u64::MAX);
        tracker.feed(&report("state=error"), || CLAUDE);
        assert!(!tracker.status(CLAUDE).expect("status").seen);
    }
}
