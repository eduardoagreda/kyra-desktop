//! The shell a new terminal of Windows opens in: the person's choice, where it is, and what starts it. macOS and
//! Linux have the shell the system says, and never ask here.

pub mod install;
pub mod start_file;
mod windows;

pub use windows::{command_on, git_bash_on, Machine};

use anyhow::anyhow;
use kyra_protocol::SpawnSpec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// What the person chose in Settings.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
pub enum ShellChoice {
    #[default]
    #[serde(rename = "git-bash")]
    GitBash,
    #[serde(rename = "powershell")]
    PowerShell,
}

/// A shell and what it is started with, so that its prompt says the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellCommand {
    pub program: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

impl ShellCommand {
    /// Has `spec` start this shell, over the variables it has already.
    pub fn start(self, spec: &mut SpawnSpec) {
        spec.command = [vec![self.program], self.args].concat();
        spec.env.extend(self.env);
    }
}

/// The choice of the preferences, kept here for those who start a shell without the app's folder at hand.
static POWERSHELL: AtomicBool = AtomicBool::new(false);

pub fn choose(choice: ShellChoice) {
    POWERSHELL.store(choice == ShellChoice::PowerShell, Ordering::Relaxed);
}

pub fn chosen() -> ShellChoice {
    if POWERSHELL.load(Ordering::Relaxed) {
        ShellChoice::PowerShell
    } else {
        ShellChoice::GitBash
    }
}

/// Git Bash's `bash.exe`, if this computer has it.
pub fn git_bash() -> Option<PathBuf> {
    on_this_machine(&|| None, git_bash_on)
}

/// What starts the shell of `choice`; without Git Bash, PowerShell. Writes Kyra's start file for Git Bash.
pub fn command(choice: ShellChoice) -> ShellCommand {
    on_this_machine(&written_start_file, |machine| command_on(machine, choice))
}

/// The program of the shell of `choice`, for who only asks which it is: nothing is written.
pub fn program(choice: ShellChoice) -> String {
    on_this_machine(&|| None, |machine| command_on(machine, choice)).program
}

fn written_start_file() -> Option<String> {
    crate::daemon::kyra_home()
        .and_then(|home| {
            let path = start_file::write(&home)?.into_os_string().into_string();
            path.map_err(|path| anyhow!("its path is not text: {path:?}"))
        })
        .inspect_err(|error| eprintln!("kyra: Git Bash starts without Kyra's file: {error:#}"))
        .ok()
}

fn on_this_machine<T>(
    start_file: &dyn Fn() -> Option<String>,
    ask: impl FnOnce(&Machine) -> T,
) -> T {
    ask(&Machine {
        git_installs: kyra_os::registry::texts(r"SOFTWARE\GitForWindows", "InstallPath"),
        var: &|name| env::var_os(name),
        exists: &is_there,
        start_file,
    })
}

/// Not `is_file`: what the Store installs is started through a link that cannot be followed.
fn is_there(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|found| !found.is_dir())
}
