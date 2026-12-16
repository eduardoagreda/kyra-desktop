//! Talking to `kyra-sessiond`: locating it, starting it, and its socket protocol. No Tauri imports.

mod attachments;
mod client;
mod input;

pub use attachments::Attachments;
pub use client::{AttachEvent, AttachHandle, DaemonClient, DaemonUnreachable};
pub use input::{InputChannel, PendingInput, Unconfirmed};

use anyhow::{bail, Context, Result};
use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// `$KYRA_HOME`, else `~/Library/Application Support/Kyra`; on Linux `$XDG_DATA_HOME/kyra`, else `~/.local/share/kyra`.
/// Always absolute, like the daemon's own.
pub fn kyra_home() -> Result<PathBuf> {
    home_from(
        env::var_os("KYRA_HOME"),
        env::var_os("XDG_DATA_HOME"),
        env::var_os("HOME"),
    )
}

fn home_from(
    kyra_home: Option<OsString>,
    xdg_data: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf> {
    let (path, source) = match kyra_home {
        Some(path) => (PathBuf::from(path), "KYRA_HOME"),
        None => {
            let home = home.filter(|h| !h.is_empty()).context("HOME is not set")?;
            (data_folder(Path::new(&home), xdg_data), "HOME")
        }
    };
    if !path.is_absolute() {
        bail!(
            "{source} must give an absolute path, got {}",
            path.display()
        );
    }
    Ok(path)
}

fn data_folder(home: &Path, xdg_data: Option<OsString>) -> PathBuf {
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support/Kyra");
    }
    // The standard says to ignore a relative one.
    xdg_data
        .map(PathBuf::from)
        .filter(|data| data.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"))
        .join("kyra")
}

/// The bundled sidecar next to the app executable; debug builds also honor `$KYRA_SESSIOND_BIN`.
pub fn sessiond_bin() -> Result<PathBuf> {
    let exe = env::current_exe().context("cannot locate the app executable")?;
    let over = if cfg!(debug_assertions) {
        env::var_os("KYRA_SESSIOND_BIN")
    } else {
        None
    };
    resolve_bin(over, cfg!(debug_assertions), &exe)
}

fn resolve_bin(over: Option<OsString>, allow_override: bool, exe: &Path) -> Result<PathBuf> {
    if let (true, Some(bin)) = (allow_override, over) {
        return Ok(PathBuf::from(bin));
    }
    let dir = exe
        .parent()
        .context("app executable has no parent directory")?;
    Ok(dir.join("kyra-sessiond"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_override_is_used_only_when_allowed() {
        let exe = Path::new("/app/Kyra");
        let over = Some(OsString::from("/evil/bin"));
        assert_eq!(
            resolve_bin(over.clone(), true, exe).unwrap(),
            Path::new("/evil/bin")
        );
        assert_eq!(
            resolve_bin(over, false, exe).unwrap(),
            Path::new("/app/kyra-sessiond")
        );
        assert_eq!(
            resolve_bin(None, true, exe).unwrap(),
            Path::new("/app/kyra-sessiond")
        );
    }

    #[test]
    fn a_missing_or_relative_home_is_an_error() {
        assert!(home_from(None, None, None).is_err());
        assert!(home_from(None, None, Some("".into())).is_err());
        assert!(home_from(None, None, Some("rel".into())).is_err());
        assert!(home_from(Some("rel/kyra".into()), None, Some("/Users/x".into())).is_err());
        let folder = |xdg: Option<&str>| {
            home_from(None, xdg.map(Into::into), Some("/Users/x".into())).unwrap()
        };
        if cfg!(target_os = "macos") {
            let mine = Path::new("/Users/x/Library/Application Support/Kyra");
            assert_eq!(folder(Some("/data")), mine);
        } else {
            assert_eq!(folder(None), Path::new("/Users/x/.local/share/kyra"));
            assert_eq!(folder(Some("rel")), Path::new("/Users/x/.local/share/kyra"));
            assert_eq!(folder(Some("/data")), Path::new("/data/kyra"));
        }
        assert_eq!(
            home_from(Some("/tmp/k".into()), None, None).unwrap(),
            Path::new("/tmp/k")
        );
    }
}
