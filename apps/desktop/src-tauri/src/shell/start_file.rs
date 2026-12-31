//! The file Git Bash starts with, `--rcfile`: it does what a login shell does and only then adds Kyra's part to
//! `PROMPT_COMMAND`, so that the person's files cannot take it away. It is Kyra's own, in Kyra's home.

use super::windows::BASH_SAYS_THE_FOLDER;
use kyra_os::private;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

const START: &str = include_str!("git_bash.bashrc");
const NAME: &str = "git-bash.bashrc";

/// Writes the file in `home`, when it is missing or differs, and says where it is.
pub fn write(home: &Path) -> io::Result<PathBuf> {
    // A replacement goes through one temporary file of this process: two terminals that open at once take turns.
    static WRITING: Mutex<()> = Mutex::new(());
    let _turn = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let quoted = format!("'{}'", BASH_SAYS_THE_FOLDER.replace('\'', r"'\''"));
    let text = START.replace("@SAYS_THE_FOLDER@", &quoted);
    let path = home.join(NAME);
    if !fs::read(&path).is_ok_and(|there| there == text.as_bytes()) {
        private::create_folder(home)?;
        private::replace_shared(home, NAME, text.as_bytes())?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{command_on, Machine, ShellChoice, ShellCommand};
    use std::fs;
    use std::process::{Command, Stdio};
    use std::time::{Duration, SystemTime};
    use tempfile::TempDir;

    /// The bash of this computer: on Windows Git's, since the one of `PATH` may be WSL's.
    fn real_bash() -> String {
        #[cfg(windows)]
        let bash = crate::shell::git_bash().expect("Git Bash");
        #[cfg(not(windows))]
        let bash = PathBuf::from("bash");
        bash.into_os_string().into_string().expect("text")
    }

    /// What a bash of these tests inherits, and no more: nothing of who runs them, their history file above all.
    const INHERITED: [&str; 10] = [
        "PATH",
        "SystemRoot",
        "SystemDrive",
        "windir",
        "ComSpec",
        "PATHEXT",
        "ProgramFiles",
        "ProgramW6432",
        "TEMP",
        "TMP",
    ];

    /// A person's home, and Kyra's apart from it.
    struct Person {
        dir: TempDir,
    }

    /// What a shell said, on each of its two ways out.
    struct Said {
        out: String,
        err: String,
    }

    impl Said {
        /// Whether the folder was said, in `OSC 9;9`, to be one of this name.
        fn folder(&self, name: &str) -> bool {
            self.out.split("\u{1b}]9;9;").skip(1).any(|after| {
                let folder = after.split("\u{1b}\\").next().unwrap_or_default();
                folder.ends_with(&format!("/{name}"))
            })
        }

        /// The lines of what was printed that the test asked for, each after its `#`.
        fn asked(&self) -> Vec<&str> {
            self.out
                .lines()
                .filter_map(|line| line.split_once("#:").map(|(_, asked)| asked))
                .collect()
        }
    }

    impl Person {
        fn new() -> Self {
            let person = Person {
                dir: tempfile::tempdir().expect("tempdir"),
            };
            for name in ["José Pérez", "child"] {
                fs::create_dir_all(person.home().join(name)).expect("folder");
            }
            person
        }

        fn home(&self) -> PathBuf {
            self.dir.path().join("home of José")
        }

        /// A file of the person's.
        fn has(&self, name: &str, text: &str) {
            fs::write(self.home().join(name), text).expect("file");
        }

        /// `.bashrc`, and where Git for Windows is not there to make it, the `.bash_profile` that reads it.
        fn has_bashrc(&self, text: &str) {
            self.has(".bashrc", text);
            #[cfg(not(windows))]
            self.has(".bash_profile", ". ~/.bashrc\n");
        }

        /// The command Kyra starts Git Bash with, its file in a home of Kyra's with a space and an accent; without the
        /// file, as before it, where `written` is false.
        fn command(&self, written: bool) -> ShellCommand {
            let kyra = self.dir.path().join("Kyra de José");
            let start_file = || {
                let path = written.then(|| write(&kyra).expect("start file"))?;
                path.into_os_string().into_string().ok()
            };
            let machine = Machine {
                git_installs: vec!["Git".into()],
                var: &|_| None,
                exists: &|_| true,
                start_file: &start_file,
            };
            let mut command = command_on(&machine, ShellChoice::GitBash);
            command.program = real_bash();
            command
        }

        /// What `command` says when `typed` is typed into it.
        fn typed(&self, command: &ShellCommand, typed: &str) -> Said {
            use std::io::Write;
            let mut shell = Command::new(&command.program);
            shell
                .args(&command.args)
                .env_clear()
                .envs(
                    INHERITED
                        .iter()
                        .filter_map(|&name| Some((name, std::env::var_os(name)?))),
                )
                .envs(&command.env)
                .env("HOME", self.home())
                .env("USERPROFILE", self.home())
                .env("HISTFILE", self.home().join(".bash_history"))
                .current_dir(self.home())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            // Without a locale, the line editing of bash 3.2 reads an accent as a key. Git Bash has its own.
            #[cfg(target_os = "macos")]
            shell.env("LC_CTYPE", "en_US.UTF-8");
            #[cfg(target_os = "linux")]
            shell.env("LC_CTYPE", "C.UTF-8");
            // Only the `pwd` of Git Bash has `-W`: elsewhere it is stood in for.
            #[cfg(not(windows))]
            shell.env("BASH_FUNC_pwd%%", "() { builtin pwd; }");
            let mut shell = shell.spawn().expect("bash");
            let mut stdin = shell.stdin.take().expect("stdin");
            stdin.write_all(typed.as_bytes()).expect("typed");
            drop(stdin);
            let said = shell.wait_with_output().expect("bash ends");
            Said {
                out: String::from_utf8_lossy(&said.stdout).into_owned(),
                err: String::from_utf8_lossy(&said.stderr).into_owned(),
            }
        }
    }

    /// Goes to a folder, fails a command and asks for its status.
    const GOES_AND_FAILS: &str = "cd 'José Pérez'\n(exit 7)\necho \"#:S=$?\"\n";

    const MINE: &str = r#"'printf "MINE:%s;" "$?"'"#;

    #[test]
    fn a_prompt_command_assigned_outright_no_longer_takes_the_folder_away() {
        let person = Person::new();
        person.has_bashrc(&format!("PROMPT_COMMAND={MINE}\n"));
        // As Kyra started it before the file.
        let before = person.typed(&person.command(false), GOES_AND_FAILS);
        assert!(before.out.contains("MINE:7;"), "{}", before.out);
        assert!(!before.folder("José Pérez"), "{:?}", before.out);

        let now = person.typed(&person.command(true), GOES_AND_FAILS);
        assert!(now.folder("José Pérez"), "{:?}\n{}", now.out, now.err);
        assert!(now.out.contains("MINE:0;"), "{:?}", now.out);
        assert!(now.out.contains("MINE:7;"), "{:?}", now.out);
        assert_eq!(now.asked(), ["S=7"], "{}", now.err);
    }

    #[test]
    fn the_folder_is_said_whatever_their_files_make_of_the_prompt_command() {
        let appends = format!(r#"PROMPT_COMMAND="${{PROMPT_COMMAND:+$PROMPT_COMMAND;}}"{MINE}"#);
        let array = format!("PROMPT_COMMAND=({MINE})");
        for (bashrc, theirs) in [(Some(&appends), true), (Some(&array), true), (None, false)] {
            let person = Person::new();
            if let Some(bashrc) = bashrc {
                person.has_bashrc(bashrc);
            }
            let said = person.typed(&person.command(true), GOES_AND_FAILS);
            assert!(said.folder("José Pérez"), "{bashrc:?}: {:?}", said.out);
            assert_eq!(
                said.out.contains("MINE:7;"),
                theirs,
                "{bashrc:?}: {}",
                said.out
            );
            assert_eq!(said.asked(), ["S=7"], "{bashrc:?}: {}", said.err);
            assert!(
                !said.err.contains("command not found"),
                "{bashrc:?}: {}",
                said.err
            );
        }
    }

    #[test]
    fn every_part_of_an_array_still_runs_after_kyras() {
        let person = Person::new();
        let version = person.typed(
            &person.command(true),
            "echo \"#:$((BASH_VERSINFO[0]*100+BASH_VERSINFO[1]))\"\n",
        );
        let version: u32 = version.asked()[0].parse().expect("version");
        person.has_bashrc(r#"PROMPT_COMMAND=('printf "ONE:%s;" "$?"' 'printf "TWO:%s;" "$?"')"#);
        let said = person.typed(&person.command(true), GOES_AND_FAILS);
        assert!(said.folder("José Pérez"), "{:?}", said.out);
        assert!(said.out.contains("ONE:7;"), "{}", said.out);
        if version >= 501 {
            assert!(said.out.contains("ONE:7;TWO:7;"), "{}", said.out);
        } else {
            eprintln!(
                "bash {version}: that the rest of an array runs needs 5.1, and is not checked"
            );
        }
    }

    #[test]
    fn nothing_of_their_files_ends_the_shell_or_stops_kyras_part() {
        for profile in [
            "set -e\nfalse && true\n",
            "set -eu\nreturn 1\n",
            "no-such-command\n. ~/no-such-file\nreturn 3\n",
            "if then (\n",
        ] {
            let person = Person::new();
            person.has(".bash_profile", profile);
            let said = person.typed(
                &person.command(true),
                "cd 'José Pérez'\nfalse && true\necho \"#:here\"\n",
            );
            assert!(said.folder("José Pérez"), "{profile:?}: {:?}", said.out);
            assert_eq!(said.asked(), ["here"], "{profile:?}: {}", said.err);
        }
    }

    #[test]
    fn the_first_of_their_profiles_is_read_and_no_other() {
        let person = Person::new();
        let files = [".bash_profile", ".bash_login", ".profile"];
        for name in files {
            person.has(name, &format!("echo '#:{name}'\n"));
        }
        for name in files {
            let said = person.typed(&person.command(true), "");
            assert_eq!(said.asked(), [name], "{}", said.err);
            fs::remove_file(person.home().join(name)).expect("remove");
        }
    }

    #[test]
    fn a_bash_started_inside_says_its_folder_and_is_handed_nothing_of_theirs() {
        let child =
            "bash --noprofile --norc -i\necho \"#:${PROMPT_COMMAND-none}\"\ncd child\nexit\n";
        let person = Person::new();
        let said = person.typed(&person.command(true), child);
        assert!(said.folder("child"), "{:?}\n{}", said.out, said.err);
        // Git for Windows exports a prompt that names a function of its own: only Kyra's names are looked for.
        assert!(!said.err.contains("__kyra"), "{}", said.err);

        person.has_bashrc("theirs() { :; }\nPROMPT_COMMAND=theirs\n");
        let said = person.typed(&person.command(true), child);
        assert_eq!(said.asked(), ["none"], "{}", said.err);
        assert!(!said.err.contains("theirs: command"), "{}", said.err);
    }

    #[test]
    fn a_bash_that_their_profile_starts_in_its_place_still_says_the_folder() {
        let person = Person::new();
        person.has(".bash_profile", "exec bash -i\n");
        let said = person.typed(&person.command(true), GOES_AND_FAILS);
        assert!(said.folder("José Pérez"), "{:?}\n{}", said.out, said.err);
        assert_eq!(said.asked(), ["S=7"], "{}", said.err);
    }

    #[test]
    fn kyras_part_is_there_once_whatever_their_files_do_with_it() {
        // How many times `pwd -W`, which is six letters, is in the variable.
        let typed =
            "w=${PROMPT_COMMAND//'pwd -W'/}; echo \"#:$(( (${#PROMPT_COMMAND} - ${#w}) / 6 ))\"\n";
        for bashrc in [
            "",
            "PROMPT_COMMAND=true\n",
            "PROMPT_COMMAND=\"${PROMPT_COMMAND:+$PROMPT_COMMAND;}true\"\n",
            "PROMPT_COMMAND=\"true;$PROMPT_COMMAND\"\n",
        ] {
            let person = Person::new();
            person.has_bashrc(bashrc);
            let said = person.typed(&person.command(true), typed);
            assert_eq!(said.asked(), ["1"], "{bashrc:?}: {}", said.err);
        }
    }

    #[test]
    fn theirs_sees_the_status_of_the_last_command() {
        let person = Person::new();
        person.has_bashrc(r#"PROMPT_COMMAND='echo "ST:$?;"'"#);
        let (mut all_seen, mut all_expected) = (Vec::new(), Vec::new());
        // Each line with the `$?` a prompt after it has, here where the last pipeline said something else.
        for lines in [
            [("true | false", "1"), ("sleep 0 &", "0")],
            [("true | false", "1"), ("f() { :; }", "0")],
            [("if true | false; then :; fi", "0"), ("(exit 7)", "7")],
            [("! false | true", "1"), ("true", "0")],
        ] {
            let typed: String = lines.iter().map(|(line, _)| format!("{line}\n")).collect();
            let said = person.typed(&person.command(true), &typed);
            all_seen.push(
                said.out
                    .split("ST:")
                    .skip(1)
                    .filter_map(|after| after.split(';').next())
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            );
            // The first is that of the prompt the shell opens with.
            all_expected.push(
                ["0"]
                    .into_iter()
                    .chain(lines.iter().map(|&(_, status)| status))
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            );
        }
        assert_eq!(all_seen, all_expected);
    }

    #[test]
    fn their_logout_file_is_read_unless_they_trap_the_exit() {
        let person = Person::new();
        person.has(".bash_logout", "echo '#:logout'\n");
        let said = person.typed(&person.command(true), "exit\n");
        assert_eq!(said.asked(), ["logout"], "{}", said.err);
        person.has(".bash_profile", "trap \"echo '#:trapped'\" EXIT\n");
        let said = person.typed(&person.command(true), "exit\n");
        assert_eq!(said.asked(), ["trapped"], "{}", said.err);
    }

    #[test]
    fn the_shell_is_as_a_login_shell_would_be() {
        let person = Person::new();
        person.has_bashrc("alias ll='ls -l'\nexport THEIRS=1\n");
        let typed = concat!(
            "echo \"#:$PATH\"\n",
            "echo \"#:${MSYSTEM-}\"\n",
            "alias | sed 's/^/#:/'\n",
            // `PROMPT_COMMAND` is Kyra's to export.
            "echo \"#:$(compgen -e | grep -v '^PROMPT_COMMAND$' | sort | tr '\\n' ' ')\"\n",
        );
        let now = person.typed(&person.command(true), typed);
        let mut login = person.command(false);
        login.env.remove("PROMPT_COMMAND");
        let login = person.typed(&login, typed);
        assert!(now.asked().len() > 3, "{}\n{}", now.out, now.err);
        assert_eq!(now.asked(), login.asked(), "{}", now.err);
    }

    /// What Git for Windows' `/etc/bash.bashrc` does once when it is read, as `-x` shows it.
    #[cfg(windows)]
    #[test]
    fn the_systems_bashrc_is_read_once_as_in_a_login_shell() {
        let person = Person::new();
        let read = |written: bool| {
            let mut command = person.command(written);
            command.args.insert(command.args.len() - 1, "-x".into());
            let said = person.typed(&command, "");
            said.err.matches("unset _warning_prefix").count()
        };
        let login = read(false);
        assert_eq!((read(true), login), (1, 1));
    }

    #[test]
    fn the_file_is_written_when_it_is_missing_or_differs_and_not_otherwise() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("Kyra de José");
        let path = write(&home).expect("written");
        let whole = fs::read_to_string(&path).expect("read");
        assert!(whole.contains("]9;9;"), "{whole}");
        // bash reads it as it is.
        assert!(!whole.contains('\r') && !whole.contains("@SAYS"), "{whole}");

        let long_ago = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let file = fs::File::options().write(true).open(&path).expect("open");
        file.set_modified(long_ago).expect("time");
        drop(file);
        write(&home).expect("left");
        let modified = fs::metadata(&path).expect("metadata").modified();
        assert_eq!(modified.expect("time"), long_ago);

        fs::write(&path, "changed by hand").expect("change");
        write(&home).expect("again");
        assert_eq!(fs::read_to_string(&path).expect("read"), whole);
        fs::remove_file(&path).expect("remove");
        write(&home).expect("again");
        assert_eq!(fs::read_to_string(&path).expect("read"), whole);
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_its_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write(dir.path()).expect("written");
        let mode = fs::metadata(path).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn terminals_that_open_at_once_never_find_half_a_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let whole = fs::read(write(dir.path()).expect("written")).expect("read");
        for _ in 0..20 {
            fs::remove_file(dir.path().join(NAME)).expect("remove");
            std::thread::scope(|scope| {
                for _ in 0..8 {
                    scope.spawn(|| {
                        let path = write(dir.path()).expect("written");
                        assert_eq!(fs::read(path).expect("read"), whole);
                    });
                }
            });
        }
    }

    #[test]
    fn what_another_kyra_left_under_way_is_not_in_the_way() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Where one temporary name for all would be: another Kyra may be writing it.
        fs::create_dir(dir.path().join(format!("{NAME}.tmp"))).expect("folder");
        write(dir.path()).expect("written");
    }

    #[test]
    fn a_home_that_cannot_be_written_is_told() {
        let dir = tempfile::tempdir().expect("tempdir");
        let taken = dir.path().join("taken");
        fs::write(&taken, "a file where the folder would be").expect("file");
        assert!(write(&taken).is_err());
    }
}
