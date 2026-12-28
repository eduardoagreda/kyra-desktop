//! Why an update ended. Every step of installing fails with one of these, and leaves the installed Kyra as it was.

use std::fmt;
use std::path::PathBuf;

#[derive(Debug)]
pub enum UpdateError {
    /// The package could not be downloaded.
    Network(String),
    /// The package is not the one the release published.
    NotVerified,
    /// The identity that signed the installed app is not in the keychain.
    NoIdentity,
    /// The folder Kyra is installed in cannot be written.
    NoPermission(PathBuf),
    Unpack(String),
    Sign(String),
    Swap(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(why) => write!(f, "the download failed: {why}"),
            Self::NotVerified => write!(f, "the package is not the one the release published"),
            Self::NoIdentity => write!(
                f,
                "the identity that signed the installed Kyra is not in the keychain"
            ),
            Self::NoPermission(path) => {
                write!(f, "there is no permission to write in {}", path.display())
            }
            Self::Unpack(why) => write!(f, "the package could not be unpacked: {why}"),
            Self::Sign(why) => write!(f, "the new version could not be signed: {why}"),
            Self::Swap(why) => write!(f, "the new version could not be put in place: {why}"),
        }
    }
}

impl std::error::Error for UpdateError {}
