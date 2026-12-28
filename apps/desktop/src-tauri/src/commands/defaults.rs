//! What "new terminal" needs from the host: the user's login shell and home folder.

use super::session::CommandError;
use crate::update::CAN_INSTALL;
use anyhow::{Context, Result};
use serde::Serialize;
use std::env;
use std::ffi::OsString;

#[derive(Debug, Serialize, PartialEq)]
pub struct Defaults {
    shell: String,
    home: String,
    /// Whether this build can install an update, known with none offered.
    #[serde(rename = "canInstall")]
    can_install: bool,
}

fn defaults_from(shell: Option<OsString>, home: Option<OsString>) -> Result<Defaults> {
    let home = home
        .filter(|h| !h.is_empty())
        .context("HOME is not set")?
        .into_string()
        .map_err(|_| anyhow::anyhow!("HOME is not valid UTF-8"))?;
    let shell = shell
        .filter(|s| !s.is_empty())
        .context("SHELL is not set")?
        .into_string()
        .map_err(|_| anyhow::anyhow!("SHELL is not valid UTF-8"))?;
    Ok(Defaults {
        shell,
        home,
        can_install: CAN_INSTALL,
    })
}

#[tauri::command]
pub fn app_defaults() -> Result<Defaults, CommandError> {
    defaults_from(env::var_os("SHELL"), env::var_os("HOME")).map_err(CommandError::from)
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
                can_install: CAN_INSTALL,
            }
        );
    }

    #[test]
    fn whether_this_build_can_install_an_update_is_said_with_no_offer() {
        let got = defaults_from(Some("/bin/zsh".into()), Some("/Users/x".into())).unwrap();
        let said = serde_json::to_value(got).expect("json");
        assert_eq!(
            said["canInstall"],
            serde_json::json!(cfg!(all(target_os = "macos", target_arch = "aarch64")))
        );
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
