//! What "new terminal" needs from the host: the user's login shell and home folder.

use super::folder::{HOME_VARIABLE, NO_HOME};
use super::session::{blocking, CommandError};
use crate::lifecycle::own_shell;
use anyhow::{Context, Result};
use serde::Serialize;
use std::env;
use std::ffi::OsString;

#[derive(Debug, Serialize, PartialEq)]
pub struct Defaults {
    shell: String,
    home: String,
}

fn defaults_from(shell: Option<OsString>, home: Option<OsString>) -> Result<Defaults> {
    let home = home
        .filter(|h| !h.is_empty())
        .context(NO_HOME)?
        .into_string()
        .map_err(|_| anyhow::anyhow!("HOME is not valid UTF-8"))?;
    let shell = shell
        .filter(|s| !s.is_empty())
        .context("SHELL is not set")?
        .into_string()
        .map_err(|_| anyhow::anyhow!("SHELL is not valid UTF-8"))?;
    Ok(Defaults { shell, home })
}

#[tauri::command]
pub async fn app_defaults() -> Result<Defaults, CommandError> {
    // On Windows the shell is looked for in the registry and the folders of `PATH`: not on the window's thread.
    blocking(|| defaults_from(own_shell(), env::var_os(HOME_VARIABLE))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_and_home_come_from_the_environment() {
        let got = defaults_from(Some("/bin/fish".into()), Some("/Users/x".into())).unwrap();
        assert_eq!(
            got,
            Defaults {
                shell: "/bin/fish".into(),
                home: "/Users/x".into(),
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_home_is_said_as_before_on_macos_and_linux() {
        let error = defaults_from(Some("/bin/zsh".into()), None).unwrap_err();
        assert_eq!(format!("{error:#}"), "HOME is not set");
    }

    #[test]
    fn a_missing_or_empty_variable_is_an_error_naming_it() {
        let no_shell = defaults_from(None, Some("/Users/x".into())).unwrap_err();
        assert!(format!("{no_shell:#}").contains("SHELL"));
        let empty_shell = defaults_from(Some("".into()), Some("/Users/x".into())).unwrap_err();
        assert!(format!("{empty_shell:#}").contains("SHELL"));
        let no_home = defaults_from(Some("/bin/zsh".into()), None).unwrap_err();
        assert!(format!("{no_home:#}").contains("HOME"));
        let empty_home = defaults_from(Some("/bin/zsh".into()), Some("".into())).unwrap_err();
        assert!(format!("{empty_home:#}").contains("HOME"));
    }
}
