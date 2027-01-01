//! A job object of Windows that only lists: every program started from one that is in it is in it too, whoever its
//! parent is now.

use crate::win;
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JobObjectBasicProcessIdList, QueryInformationJobObject,
    JOBOBJECT_BASIC_PROCESS_ID_LIST,
};

// The list the system fills is of numbers 64 bits wide, read as `usize`: on a system of 32 bits it would be read wrong.
const _: () = assert!(size_of::<usize>() == 8);

/// How many times the list is asked for again with more room.
const TRIES: usize = 8;

/// The list of what a lane started. It has no limits: letting it go ends nobody, and nothing leaves it by itself.
// Breakaway stays refused: MSYS2 asks for it by itself whenever the job allows it, and Git Bash's programs would leave.
pub struct Job(OwnedHandle);

impl Job {
    pub fn new() -> io::Result<Job> {
        // SAFETY: no attributes and no name; the handle is new.
        unsafe { win::owned(CreateJobObjectW(null(), null())) }.map(Job)
    }

    /// What to put a process in the job with, good while `self` lives.
    pub(crate) fn handle(&self) -> HANDLE {
        self.0.as_raw_handle()
    }

    /// The numbers of the processes in the job now; none if the system does not say. A job that outgrows the room
    /// every time it is asked gives those that fit the last time.
    pub fn members(&self) -> Vec<u32> {
        // Words, for the alignment: one for the two counts, then one for each number.
        let mut room = vec![0_usize; 9];
        let mut tries = 0;
        loop {
            tries += 1;
            // SAFETY: the buffer is as long as said and outlives the call.
            let done = unsafe {
                QueryInformationJobObject(
                    self.0.as_raw_handle(),
                    JobObjectBasicProcessIdList,
                    room.as_mut_ptr().cast(),
                    size_of_val(room.as_slice()) as u32,
                    null_mut(),
                )
            };
            let more = done == 0
                && io::Error::last_os_error().raw_os_error() == Some(ERROR_MORE_DATA as i32);
            if done == 0 && !more {
                return Vec::new();
            }
            // SAFETY: the buffer begins with the structure the call filled, and is aligned for it.
            let counts = unsafe { &*room.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() };
            let (all, listed) = (
                counts.NumberOfAssignedProcesses as usize,
                counts.NumberOfProcessIdsInList as usize,
            );
            if (!more && listed >= all) || tries == TRIES {
                return room[1..=listed]
                    .iter()
                    .filter_map(|&pid| u32::try_from(pid).ok())
                    .collect();
            }
            // Room for what was there, and for some begun meanwhile.
            let length = (room.len() * 2).max(all + 9);
            room.resize(length, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::{exists, process_name};
    use crate::stop::kill_hard;
    use std::io::Write;
    use std::process::{Child, Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

    /// A shell that waits to be told what to do, in `job` before it does anything. Everything in the job is ended
    /// when this is let go.
    struct Shell<'a>(Child, &'a Job);

    impl<'a> Shell<'a> {
        fn in_job(job: &'a Job) -> Shell<'a> {
            let child = Command::new("cmd")
                .arg("/q")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("cmd");
            // SAFETY: two handles that live through the call.
            win::check(unsafe { AssignProcessToJobObject(job.handle(), child.as_raw_handle()) })
                .expect("assign");
            Shell(child, job)
        }

        fn say(&mut self, lines: &str) {
            let input = self.0.stdin.as_mut().expect("stdin");
            input.write_all(lines.as_bytes()).expect("said");
        }
    }

    impl Drop for Shell<'_> {
        fn drop(&mut self) {
            for pid in self.1.members() {
                let _ = kill_hard(pid);
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    const PING: &str = "ping -n 60 127.0.0.1 >nul";

    fn named(job: &Job, name: &str) -> Vec<u32> {
        job.members()
            .into_iter()
            .filter(|&pid| process_name(pid).is_some_and(|n| n.eq_ignore_ascii_case(name)))
            .collect()
    }

    /// What `ask` gives once it has `count`, within 10 s.
    fn wait_for(count: usize, ask: impl Fn() -> Vec<u32>) -> Vec<u32> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let found = ask();
            if found.len() >= count || Instant::now() >= deadline {
                return found;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_job_lists_a_grandchild_whose_parent_ended() {
        let job = Job::new().expect("job");
        let mut shell = Shell::in_job(&job);
        shell.say(&format!("start /b {PING}\r\nexit\r\n"));
        shell.0.wait().expect("the shell ends");
        let pings = wait_for(1, || named(&job, "ping"));
        assert_eq!(pings.len(), 1, "{:?}", job.members());
        assert!(exists(pings[0]));
    }

    #[test]
    fn a_list_longer_than_the_first_room_is_whole() {
        let job = Job::new().expect("job");
        let mut shell = Shell::in_job(&job);
        shell.say(&format!("start /b {PING}\r\n").repeat(12));
        assert_eq!(wait_for(12, || named(&job, "ping")).len(), 12);
    }

    #[test]
    fn letting_a_job_go_ends_nobody() {
        let job = Job::new().expect("job");
        let kept = Job::new().expect("job");
        let mut child = crate::ended::Ended(
            Command::new("ping")
                .args(["-n", "60", "127.0.0.1"])
                .stdout(Stdio::null())
                .spawn()
                .expect("ping"),
        );
        for holder in [&kept, &job] {
            // SAFETY: two handles that live through the call.
            win::check(unsafe {
                AssignProcessToJobObject(holder.handle(), child.0.as_raw_handle())
            })
            .expect("assign");
        }
        assert_eq!(job.members(), vec![child.0.id()]);
        drop(job);
        thread::sleep(Duration::from_millis(300));
        assert!(child.0.try_wait().expect("asked").is_none());
    }
}
