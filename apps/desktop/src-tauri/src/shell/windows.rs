//! Where the shells of Windows are and what starts each, decided over what it is told of a computer.

use super::{ShellChoice, ShellCommand};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What is asked of a computer.
pub struct Machine<'a> {
    /// Where the registry says Git for Windows is: for the whole computer, then for this account.
    pub git_installs: Vec<String>,
    pub var: &'a dyn Fn(&str) -> Option<OsString>,
    /// Whether there is a file at this path.
    pub exists: &'a dyn Fn(&Path) -> bool,
    /// Kyra's start file for Git Bash, made ready and asked for only for it; `None` where it cannot be written.
    pub start_file: &'a dyn Fn() -> Option<String>,
}

/// Says the folder in `OSC 9;9`, as Windows writes it, and leaves `$?` as it was for what runs next, but under
/// `set -e`, where giving back a failure would end the shell. It does not end with `;`, so that what a `.bashrc`
/// appends to it is still read.
/// A `PROMPT_COMMAND` of theirs does not see the `PIPESTATUS` of the last pipeline: made again by Kyra's part, one older than `$?`
/// would leave a wrong `$?`.
pub(super) const BASH_SAYS_THE_FOLDER: &str = r#"__kyra_s=$?; printf '\e]9;9;%s\e\\' "$(pwd -W)"; __kyra_r() { return $1; }; case $- in *e*) ;; *) __kyra_r $__kyra_s ;; esac"#;

/// Puts a prompt around the one there is once the person's profile ran, which says the folder in `OSC 9;9` and then
/// calls it with `$?` as it was: an error nobody is told of is how it is set to false. It has no `"`, which would have
/// to survive two readings of the command line.
const POWERSHELL_SAYS_THE_FOLDER: &str = concat!(
    "$global:KyraPrompt = $function:prompt; ",
    "function global:prompt { ",
    "$ok = $?; ",
    "$e = [string][char]27; ",
    "$at = $executionContext.SessionState.Path.CurrentLocation.ProviderPath; ",
    r"$say = $e + ']9;9;' + $at + $e + '\'; ",
    "if (-not $ok) { Write-Error 'Kyra' -ErrorAction Ignore }; ",
    "$theirs = [string](& $global:KyraPrompt); ",
    "if (-not $theirs) { $theirs = 'PS> ' }; ",
    "$say + $theirs }",
);

/// Git Bash's `bash.exe`: where the registry says Git for Windows is, where its installer puts it, or around the
/// `git.exe` of `PATH`.
pub fn git_bash_on(machine: &Machine) -> Option<PathBuf> {
    let under = |name, folder: &str| {
        let base = (machine.var)(name).filter(|base| !base.is_empty())?;
        Some(PathBuf::from(base).join(folder))
    };
    let registered = machine.git_installs.iter().filter(|at| !at.is_empty());
    let installed = [
        under("ProgramFiles", "Git"),
        under("LOCALAPPDATA", "Programs").map(|programs| programs.join("Git")),
    ];
    registered
        .map(PathBuf::from)
        .chain(installed.into_iter().flatten())
        .chain(in_path(machine, "git.exe").filter_map(|git| folder_of_git(&git)))
        .map(|git| git.join("bin").join("bash.exe"))
        .find(|bash| (machine.exists)(bash) && !is_of_windows(machine, bash))
}

/// What starts the shell of `choice`. Git Bash that is not there gives way to PowerShell.
pub fn command_on(machine: &Machine, choice: ShellChoice) -> ShellCommand {
    let git_bash = match choice {
        ShellChoice::GitBash => git_bash_on(machine).and_then(utf8),
        ShellChoice::PowerShell => None,
    };
    match git_bash {
        Some(program) => bash(machine, program),
        None => powershell(machine),
    }
}

/// With Kyra's start file, which the person's files cannot undo. Without it, a login shell whose `PROMPT_COMMAND`
/// says the folder, unless a file of theirs assigns it outright.
fn bash(machine: &Machine, program: String) -> ShellCommand {
    // Without it, a login shell of MSYS2 may go to the home folder.
    let mut env = BTreeMap::from([("CHERE_INVOKING".into(), "1".into())]);
    let args = match (machine.start_file)() {
        Some(file) => {
            // bash reads `/etc/bash.bashrc` before the file it is given; this has it return at once, and the file
            // unsets it, so that it is read once, from `/etc/profile`.
            env.insert("CYG_SYS_BASHRC".into(), "1".into());
            vec!["--rcfile".into(), file, "-i".into()]
        }
        None => {
            env.insert("PROMPT_COMMAND".into(), prompt_command(machine));
            vec!["--login".into(), "-i".into()]
        }
    };
    ShellCommand { program, args, env }
}

/// Kyra's part, and after it the `PROMPT_COMMAND` of the environment.
fn prompt_command(machine: &Machine) -> String {
    let theirs = (machine.var)("PROMPT_COMMAND").and_then(|theirs| theirs.into_string().ok());
    match theirs.filter(|theirs| !theirs.is_empty()) {
        // On a line of its own, however theirs ends.
        Some(theirs) => format!("{BASH_SAYS_THE_FOLDER}\n{theirs}"),
        None => BASH_SAYS_THE_FOLDER.into(),
    }
}

/// PowerShell 7 where it is, which `PATH` or its usual folder says; else the one of Windows.
fn powershell(machine: &Machine) -> ShellCommand {
    let usual = (machine.var)("ProgramFiles")
        .filter(|programs| !programs.is_empty())
        .map(|programs| {
            PathBuf::from(programs)
                .join("PowerShell")
                .join("7")
                .join("pwsh.exe")
        });
    let seventh = in_path(machine, "pwsh.exe")
        .chain(usual)
        .find(|pwsh| (machine.exists)(pwsh))
        .and_then(utf8);
    let args = ["-NoLogo", "-NoExit", "-Command", POWERSHELL_SAYS_THE_FOLDER];
    ShellCommand {
        program: seventh.unwrap_or_else(|| "powershell.exe".into()),
        args: args.map(String::from).to_vec(),
        env: BTreeMap::new(),
    }
}

/// Each `file` of `PATH`, in order, from its folders that are whole paths. A folder is looked at only when the ones
/// before it did not do.
fn in_path<'a>(machine: &'a Machine, file: &'a str) -> impl Iterator<Item = PathBuf> + 'a {
    let path = (machine.var)("PATH").unwrap_or_default();
    let folders: Vec<_> = std::env::split_paths(&path).collect();
    folders
        .into_iter()
        .filter(|folder| folder.is_absolute())
        .map(move |folder| folder.join(file))
        .filter(|found| (machine.exists)(found))
}

/// Git's folder, from `cmd\git.exe`, `bin\git.exe` or `mingw64\bin\git.exe` in it.
fn folder_of_git(git: &Path) -> Option<PathBuf> {
    let named = |folder: &Path, name: &str| {
        folder
            .file_name()
            .is_some_and(|own| own.eq_ignore_ascii_case(name))
    };
    let folder = git.parent()?;
    let above = folder.parent()?;
    if named(folder, "bin") && named(above, "mingw64") {
        return above.parent().map(Path::to_path_buf);
    }
    (named(folder, "cmd") || named(folder, "bin")).then(|| above.to_path_buf())
}

/// Whether `bash` is one of Windows' own, such as that of WSL in `System32`, by whatever link it is reached.
fn is_of_windows(machine: &Machine, bash: &Path) -> bool {
    let real = |path: PathBuf| {
        let real = path.canonicalize().unwrap_or(path);
        PathBuf::from(real.to_string_lossy().to_lowercase())
    };
    (machine.var)("SystemRoot")
        .filter(|root| !root.is_empty())
        .is_some_and(|root| real(bash.to_path_buf()).starts_with(real(root.into())))
}

fn utf8(path: PathBuf) -> Option<String> {
    path.into_os_string().into_string().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;
    use tempfile::TempDir;

    /// A computer of folders in a temporary one, and of the variables and registry a test says.
    struct Computer {
        dir: TempDir,
        installs: Vec<String>,
        vars: HashMap<&'static str, OsString>,
        start_file: Option<String>,
    }

    impl Computer {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let mut computer = Computer {
                dir,
                installs: Vec::new(),
                vars: HashMap::new(),
                start_file: Some("Kyra/git-bash.bashrc".into()),
            };
            for (name, folder) in [
                ("ProgramFiles", "Program Files"),
                ("LOCALAPPDATA", "Local"),
                ("SystemRoot", "Windows"),
            ] {
                let path = computer.path(folder);
                computer.vars.insert(name, path.into());
            }
            computer
        }

        fn path(&self, relative: &str) -> PathBuf {
            relative
                .split('/')
                .fold(self.dir.path().to_path_buf(), |path, part| path.join(part))
        }

        fn file(&self, relative: &str) -> PathBuf {
            let path = self.path(relative);
            fs::create_dir_all(path.parent().expect("parent")).expect("folders");
            fs::write(&path, "").expect("file");
            path
        }

        fn in_path(&mut self, folders: &[&str]) {
            let folders = folders.iter().map(|folder| self.path(folder));
            let path = std::env::join_paths(folders).expect("PATH");
            self.vars.insert("PATH", path);
        }

        fn ask<T>(&self, ask: impl FnOnce(&Machine) -> T) -> T {
            ask(&Machine {
                start_file: &|| self.start_file.clone(),
                git_installs: self.installs.clone(),
                var: &|name| self.vars.get(name).cloned(),
                exists: &|path| path.is_file(),
            })
        }

        fn found(&self) -> Option<PathBuf> {
            self.ask(git_bash_on)
        }

        fn registered(&mut self, folder: &str) {
            let path = self.path(folder);
            self.installs.push(path.to_str().expect("utf-8").into());
        }
    }

    #[test]
    fn git_bash_is_looked_for_where_the_registry_says_first_and_path_last() {
        let mut computer = Computer::new();
        assert_eq!(computer.found(), None);
        computer.in_path(&["Elsewhere/cmd"]);
        computer.file("Elsewhere/cmd/git.exe");
        let from_path = computer.file("Elsewhere/bin/bash.exe");
        assert_eq!(computer.found(), Some(from_path));
        let own = computer.file("Local/Programs/Git/bin/bash.exe");
        assert_eq!(computer.found(), Some(own));
        let all = computer.file("Program Files/Git/bin/bash.exe");
        assert_eq!(computer.found(), Some(all));
        let account = computer.file("Account/bin/bash.exe");
        let machine = computer.file("Machine/bin/bash.exe");
        computer.registered("Gone");
        computer.registered("Account");
        assert_eq!(computer.found(), Some(account));
        computer.installs.clear();
        computer.registered("Machine");
        computer.registered("Account");
        assert_eq!(computer.found(), Some(machine));
    }

    #[test]
    fn gits_folder_is_worked_out_from_each_place_its_git_is_in() {
        for git in [
            "Git/cmd/git.exe",
            "Git/bin/git.exe",
            "Git/mingw64/bin/git.exe",
        ] {
            let mut computer = Computer::new();
            computer.file(git);
            let folder = git.rsplit_once('/').expect("folder").0;
            computer.in_path(&["Nothing", folder]);
            assert_eq!(computer.found(), None, "{git}: no bash.exe");
            let bash = computer.file("Git/bin/bash.exe");
            assert_eq!(computer.found(), Some(bash), "{git}");
        }
    }

    #[test]
    fn a_git_of_another_shape_says_nothing_of_git_bash() {
        let mut computer = Computer::new();
        computer.file("Tool/git.exe");
        computer.file("Tool/bin/bash.exe");
        computer.file("bin/bash.exe");
        computer.in_path(&["Tool"]);
        assert_eq!(computer.found(), None);
        // Nor does one reached from wherever Kyra happens to be.
        computer.vars.insert("PATH", "cmd".into());
        assert_eq!(computer.found(), None);
    }

    #[test]
    fn path_is_not_looked_through_once_git_bash_is_found() {
        let mut computer = Computer::new();
        let bash = computer.file("Program Files/Git/bin/bash.exe");
        computer.in_path(&["Far/cmd"]);
        let asked = std::cell::RefCell::new(Vec::new());
        let found = git_bash_on(&Machine {
            start_file: &|| None,
            git_installs: Vec::new(),
            var: &|name| computer.vars.get(name).cloned(),
            exists: &|path| {
                asked.borrow_mut().push(path.to_path_buf());
                path.is_file()
            },
        });
        assert_eq!(found, Some(bash));
        // A folder of `PATH` on a network that does not answer is not waited for.
        let git = computer.path("Far/cmd/git.exe");
        assert!(!asked.borrow().contains(&git), "{asked:?}");
    }

    #[test]
    fn an_empty_program_files_names_no_powershell_of_the_folder_kyra_is_in() {
        let command = powershell(&Machine {
            start_file: &|| None,
            git_installs: Vec::new(),
            var: &|name| (name == "ProgramFiles").then(OsString::new),
            exists: &|_| true,
        });
        assert_eq!(command.program, "powershell.exe");
    }

    #[test]
    fn the_bash_of_wsl_is_never_git_bash() {
        let mut computer = Computer::new();
        computer.file("Windows/System32/bash.exe");
        computer.file("Windows/System32/git.exe");
        computer.in_path(&["Windows/System32"]);
        assert_eq!(computer.found(), None);
        // Nor where the registry names a folder of Windows that has `bin\bash.exe`.
        computer.file("Windows/Subsystem/bin/bash.exe");
        computer.registered("Windows/Subsystem");
        assert_eq!(computer.found(), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_bash_of_wsl_is_not_git_bash_when_reached_by_a_link() {
        let mut computer = Computer::new();
        computer.file("Windows/System32/bash.exe");
        fs::create_dir(computer.path("Git")).expect("folder");
        std::os::unix::fs::symlink(computer.path("Windows/System32"), computer.path("Git/bin"))
            .expect("link");
        computer.registered("Git");
        assert_eq!(computer.found(), None);
    }

    const SAY: &str = r#"__kyra_s=$?; printf '\e]9;9;%s\e\\' "$(pwd -W)"; __kyra_r() { return $1; }; case $- in *e*) ;; *) __kyra_r $__kyra_s ;; esac"#;

    /// The bash of this computer: on Windows Git's, since the one of `PATH` may be WSL's.
    fn real_bash() -> PathBuf {
        #[cfg(windows)]
        return super::super::git_bash().expect("Git Bash");
        #[cfg(not(windows))]
        PathBuf::from("bash")
    }

    /// What an interactive bash with Kyra's prompt command prints when `typed` is typed into it.
    fn typed_into_bash(typed: &str) -> String {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let home = tempfile::tempdir().expect("tempdir");
        let mut bash = Command::new(real_bash())
            .args(["--noprofile", "--norc", "-i"])
            // Nothing of who runs the tests: their history above all.
            .env("HOME", home.path())
            .env("HISTFILE", home.path().join(".bash_history"))
            .env("PROMPT_COMMAND", BASH_SAYS_THE_FOLDER)
            .env_remove("BASH_ENV")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("bash");
        let mut stdin = bash.stdin.take().expect("stdin");
        stdin.write_all(typed.as_bytes()).expect("typed");
        drop(stdin);
        let said = bash.wait_with_output().expect("bash ends");
        String::from_utf8_lossy(&said.stdout).into_owned()
    }

    #[test]
    fn the_prompt_command_leaves_the_last_status_as_it_was() {
        let said = typed_into_bash("false\necho \"status=$?\"\n");
        assert!(said.contains("status=1"), "{said:?}");
    }

    #[test]
    fn under_set_e_the_prompt_command_does_not_end_the_shell() {
        // A failure `set -e` lets through: giving it back from the prompt command would not be.
        let said = typed_into_bash("set -e\nfalse && true\necho still-here\n");
        assert!(said.contains("still-here"), "{said:?}");
    }

    #[test]
    fn git_bash_starts_with_kyras_file() {
        let computer = Computer::new();
        let bash = computer.file("Program Files/Git/bin/bash.exe");
        let command = computer.ask(|m| command_on(m, ShellChoice::GitBash));
        assert_eq!(command.program, bash.to_str().expect("utf-8"));
        assert_eq!(command.args, ["--rcfile", "Kyra/git-bash.bashrc", "-i"]);
        assert_eq!(
            command.env,
            BTreeMap::from([
                ("CHERE_INVOKING".into(), "1".into()),
                ("CYG_SYS_BASHRC".into(), "1".into()),
            ])
        );
    }

    #[test]
    fn without_its_file_git_bash_is_a_login_shell_whose_prompt_command_says_the_folder() {
        let mut computer = Computer::new();
        computer.start_file = None;
        let bash = computer.file("Program Files/Git/bin/bash.exe");
        let command = computer.ask(|m| command_on(m, ShellChoice::GitBash));
        assert_eq!(command.program, bash.to_str().expect("utf-8"));
        assert_eq!(command.args, ["--login", "-i"]);
        assert_eq!(
            command.env,
            BTreeMap::from([
                ("CHERE_INVOKING".into(), "1".into()),
                ("PROMPT_COMMAND".into(), SAY.into()),
            ])
        );
    }

    #[test]
    fn a_prompt_command_of_the_persons_runs_after_kyras() {
        let mut computer = Computer::new();
        computer.file("Program Files/Git/bin/bash.exe");
        // With its file, theirs reaches the shell as every variable of the environment does.
        computer.start_file = None;
        computer.vars.insert("PROMPT_COMMAND", "history -a;".into());
        let command = computer.ask(|m| command_on(m, ShellChoice::GitBash));
        assert_eq!(command.env["PROMPT_COMMAND"], format!("{SAY}\nhistory -a;"));
    }

    #[test]
    fn powershell_is_the_seventh_where_it_is_and_the_one_of_windows_otherwise() {
        let mut computer = Computer::new();
        computer.file("Program Files/Git/bin/bash.exe");
        let ask = |c: &Computer| c.ask(|m| command_on(m, ShellChoice::PowerShell));
        assert_eq!(ask(&computer).program, "powershell.exe");
        let installed = computer.file("Program Files/PowerShell/7/pwsh.exe");
        assert_eq!(ask(&computer).program, installed.to_str().expect("utf-8"));
        computer.in_path(&["Store"]);
        let in_path = computer.file("Store/pwsh.exe");
        assert_eq!(ask(&computer).program, in_path.to_str().expect("utf-8"));
    }

    #[test]
    fn powershell_is_started_with_a_prompt_around_the_persons() {
        let computer = Computer::new();
        let command = computer.ask(|m| command_on(m, ShellChoice::PowerShell));
        assert_eq!(command.args[..3], ["-NoLogo", "-NoExit", "-Command"]);
        let script = &command.args[3];
        assert!(
            script.starts_with("$global:KyraPrompt = $function:prompt; "),
            "{script}"
        );
        assert!(script.contains("]9;9;"), "{script}");
        assert!(script.contains("& $global:KyraPrompt"), "{script}");
        // A quote would have to survive two readings of the command line.
        assert!(!script.contains('"'), "{script}");
        assert!(command.env.is_empty());
    }

    #[test]
    fn without_git_bash_its_choice_opens_powershell() {
        let computer = Computer::new();
        assert_eq!(
            computer.ask(|m| command_on(m, ShellChoice::GitBash)),
            computer.ask(|m| command_on(m, ShellChoice::PowerShell))
        );
    }
}
