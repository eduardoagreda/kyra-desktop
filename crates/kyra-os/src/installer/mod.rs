//! Ending Kyra before the installer of Windows changes its files. Only Kyra's own programs that run from the folder
//! being changed: never one for its name alone. The app is asked to close its window and the service to end, which
//! lets it save; what is left after a wait is ended by force. On Unix no program is found, so there is nothing to end.

use crate::processes;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

/// How long a program that was asked to end has to do so.
const ASKED: Duration = Duration::from_secs(10);
/// How long one ended by force has to be gone.
const KILLED: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(100);

/// One of the two programs of Kyra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    App,
    Service,
}

impl Program {
    /// The one whose file `image` is, by its name: the folder is for the caller to see to.
    fn of(image: &Path) -> Option<Program> {
        let name = image.file_name()?.to_str()?;
        [
            ("kyra-desktop.exe", Program::App),
            ("kyra-sessiond.exe", Program::Service),
        ]
        .into_iter()
        .find(|(own, _)| name.eq_ignore_ascii_case(own))
        .map(|(_, program)| program)
    }
}

/// What ending asks of the computer.
trait System {
    /// Each program of Kyra that runs from the folder.
    fn running(&self) -> Vec<(u32, Program)>;
    fn ask(&self, pid: u32, program: Program) -> io::Result<()>;
    fn kill(&self, pid: u32) -> io::Result<()>;
    fn wait(&self, time: Duration);
    /// The time passed since some moment of the computer's own.
    fn passed(&self) -> Duration;
}

struct Computer(PathBuf, Instant);

impl Computer {
    fn of(folder: &Path) -> Computer {
        Computer(folder.into(), Instant::now())
    }
}

impl System for Computer {
    fn running(&self) -> Vec<(u32, Program)> {
        processes::programs_in(&self.0)
            .into_iter()
            // The one who asks, when it is run from the folder itself.
            .filter(|&(pid, _)| pid != std::process::id())
            .filter_map(|(pid, image)| Some((pid, Program::of(&image)?)))
            .collect()
    }

    fn ask(&self, pid: u32, program: Program) -> io::Result<()> {
        system::ask(pid, program, &self.0)
    }

    fn kill(&self, pid: u32) -> io::Result<()> {
        system::kill(pid, &self.0)
    }

    fn wait(&self, time: Duration) {
        thread::sleep(time);
    }

    fn passed(&self) -> Duration {
        self.1.elapsed()
    }
}

/// Whether a program of Kyra runs from `folder`.
pub fn runs_from(folder: &Path) -> bool {
    !Computer::of(folder).running().is_empty()
}

/// Ends the programs of Kyra that run from `folder`; says which one could not be ended.
pub fn end_in(folder: &Path) -> Result<(), Program> {
    end(&Computer::of(folder))
}

/// The app first: one that is left would start the service again.
fn end(system: &dyn System) -> Result<(), Program> {
    for program in [Program::App, Program::Service] {
        let running = || {
            let all = system.running().into_iter();
            all.filter(|&(_, one)| one == program).map(|(pid, _)| pid)
        };
        // By the clock and not by the number of looks: a look reads every process, which may take long. What a look
        // still finds after a wait is given to `again`.
        let gone = |within: Duration, again: &mut dyn FnMut(&[u32])| {
            let until = system.passed() + within;
            loop {
                let left: Vec<u32> = running().collect();
                if left.is_empty() {
                    return true;
                }
                if system.passed() >= until {
                    return false;
                }
                system.wait(POLL);
                again(&left);
            }
        };
        // Those the request did not reach, such as an app with no window yet: asked again while there is time.
        let mut unasked = Vec::new();
        for pid in running() {
            if let Err(error) = system.ask(pid, program) {
                eprintln!("kyra: {program:?} {pid} could not be asked to end: {error}");
                unasked.push(pid);
            }
        }
        let asked_again = &mut |left: &[u32]| {
            unasked.retain(|&pid| left.contains(&pid) && system.ask(pid, program).is_err());
        };
        if gone(ASKED, asked_again) {
            continue;
        }
        for pid in running() {
            if let Err(error) = system.kill(pid) {
                eprintln!("kyra: {program:?} {pid} could not be ended: {error}");
            }
        }
        if !gone(KILLED, &mut |_| {}) {
            return Err(program);
        }
    }
    // One that was started meanwhile.
    match system.running().first() {
        Some(&(_, program)) => Err(program),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
