//! Runs a program only when Windows says its signature holds and it was made by the signer asked for. Only Windows
//! has such programs: elsewhere nothing is run.

use std::fmt;
use std::io;
use std::path::Path;

#[cfg(windows)]
mod windows;

/// Whether this system can check a signature, and so run what [`run`] is given.
pub const SUPPORTED: bool = cfg!(windows);

/// Why a program was not run.
#[derive(Debug)]
pub enum Error {
    /// It has no signature, one that does not hold, or one of somebody else. It was never started.
    Untrusted(String),
    /// The system's own error, of holding the file or of starting it.
    System(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Untrusted(why) => write!(f, "not trusted: {why}"),
            Error::System(cause) => cause.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(cause: io::Error) -> Self {
        Error::System(cause)
    }
}

/// Runs the program at `path`, a whole path, with `args`, and gives the code it ended with. Its signature must hold and
/// name `signer`, the whole subject of the certificate as [`signer`] writes it. From before that is looked at until the
/// program has ended, nobody can write, rename or replace the file, so that what runs is what was checked.
pub fn run(path: &Path, signer: &str, args: &[&str]) -> Result<u32, Error> {
    #[cfg(windows)]
    return windows::run(path, signer, args);
    #[cfg(not(windows))]
    {
        let _ = (path, signer, args);
        Err(io::Error::from(io::ErrorKind::Unsupported).into())
    }
}

/// The subject of the certificate that signed `path`, such as `C=DE, O=…, CN=…`, if the signature holds.
#[cfg(windows)]
pub fn signer(path: &Path) -> Result<String, Error> {
    windows::signer(path)
}
