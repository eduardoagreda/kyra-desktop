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
    /// Whether something of its certificates was revoked could not be asked, so it was not started.
    Unchecked(String),
    /// The system's own error, of holding the file or of starting it.
    System(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Untrusted(why) => write!(f, "not trusted: {why}"),
            Error::Unchecked(why) => write!(f, "not checked: {why}"),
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

/// Runs the program at `path`, a whole path, with `args`, in the system's folder, and gives the code it ended with. Its
/// signature must hold and name `signer`, the whole subject of the certificate as [`signer`] writes it. From before
/// that is looked at until the program has ended, nobody can write, rename or replace the file, and what is started is
/// that very file, whatever the folders of `path` lead to by then. A file whose own name does not end in `.exe`, in any
/// capitals, is refused with `InvalidInput` before its signature is looked at.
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

/// What a signature Windows did not find good is told as, by the number it answered.
#[cfg_attr(not(windows), allow(dead_code))]
fn refused(verdict: u32) -> Error {
    // `CERT_E_REVOCATION_FAILURE`, `CRYPT_E_NO_REVOCATION_CHECK` and `CRYPT_E_REVOCATION_OFFLINE`.
    const UNASKED: [u32; 3] = [0x800b_010e, 0x8009_2012, 0x8009_2013];
    let why = format!("Windows answers 0x{verdict:08x} to its signature");
    if UNASKED.contains(&verdict) {
        Error::Unchecked(why)
    } else {
        Error::Untrusted(why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_revocation_nobody_could_answer_is_told_apart_from_a_bad_signature() {
        for offline in [0x800b_010e, 0x8009_2012, 0x8009_2013] {
            assert!(
                matches!(refused(offline), Error::Unchecked(_)),
                "{offline:x}"
            );
        }
        // Revoked, and a digest that does not fit.
        for bad in [0x800b_010c, 0x8009_6010] {
            assert!(matches!(refused(bad), Error::Untrusted(_)), "{bad:x}");
        }
    }
}
