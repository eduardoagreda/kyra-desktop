//! The guard of the tests that start a program.

use std::process::Child;

/// Ends the program a test started, whether its assertions held or not.
pub(crate) struct Ended(pub(crate) Child);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
