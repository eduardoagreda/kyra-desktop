//! What Kyra asks of the operating system, one piece per module: `mod.rs` says what each promises, and each system
//! has its own file.

use std::fmt;
use std::io;

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
compile_error!("kyra-os has no code for this system yet: each piece needs a file for it");

pub mod channel;
#[cfg(windows)]
pub mod console;
pub mod detached;
#[cfg(test)]
mod ended;
pub mod ending;
pub mod files;
pub mod installer;
#[cfg(windows)]
pub mod job;
pub mod lock;
#[cfg(windows)]
pub mod open;
mod pid;
pub mod private;
pub mod processes;
pub mod registry;
pub mod run;
pub mod signed;
pub mod stop;
#[cfg(windows)]
mod win;

/// The step that failed, in front of the system's own error.
#[derive(Debug)]
struct Step {
    step: &'static str,
    cause: io::Error,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.step, self.cause)
    }
}

impl std::error::Error for Step {}

fn failed(step: &'static str) -> impl FnOnce(io::Error) -> io::Error {
    move |cause| io::Error::new(cause.kind(), Step { step, cause })
}

/// Takes apart the error of an operation of several steps: which step failed, and the system's own error, for a
/// caller that words its messages itself. An error that names no step comes back as it was.
pub fn step_of(error: io::Error) -> (Option<&'static str>, io::Error) {
    match error.downcast::<Step>() {
        Ok(Step { step, cause }) => (Some(step), cause),
        Err(error) => (None, error),
    }
}
