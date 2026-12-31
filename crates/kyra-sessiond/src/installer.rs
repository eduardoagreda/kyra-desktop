//! `kyra-sessiond installer`: what the installer of Windows asks before it changes or removes Kyra's files
//! (`apps/desktop/src-tauri/windows/hooks.nsh`, which reads the exit code). It is run from a copy of the new version,
//! so that it works whatever is installed. Private to the installer.

use kyra_os::installer;
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

/// `running` found nothing, or `end` ended all of it.
const CLEAR: u8 = 0;
const NOT_ENDED: u8 = 1;
const USAGE: u8 = 2;
/// `running` found a program of Kyra.
const RUNNING: u8 = 3;

/// Runs `running <folder>` or `end <folder>`.
pub fn run(args: &[OsString]) -> ExitCode {
    ExitCode::from(code(args))
}

fn code(args: &[OsString]) -> u8 {
    let [word, folder] = args else {
        return usage();
    };
    let folder = Path::new(folder);
    // A relative one would be looked for below wherever the installer happens to run.
    if !folder.is_absolute() {
        return usage();
    }
    match word.to_str() {
        Some("running") if installer::runs_from(folder) => RUNNING,
        Some("running") => CLEAR,
        Some("end") => match installer::end_in(folder) {
            Ok(()) => CLEAR,
            Err(program) => {
                eprintln!("kyra-sessiond: Kyra's {program:?} could not be ended");
                NOT_ENDED
            }
        },
        _ => usage(),
    }
}

fn usage() -> u8 {
    eprintln!("usage: kyra-sessiond installer running|end <absolute folder>");
    USAGE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_nothing_runs_from_is_clear() {
        let folder = tempfile::tempdir().expect("folder");
        let of = |word: &str| code(&[word.into(), folder.path().into()]);
        assert_eq!((of("running"), of("end")), (CLEAR, CLEAR));
    }

    #[test]
    fn anything_else_is_refused() {
        let folder = std::env::temp_dir().into_os_string();
        let refused: [&[OsString]; 5] = [
            &[],
            &["end".into()],
            &["end".into(), "relative".into()],
            &["stop".into(), folder.clone()],
            &["end".into(), folder.clone(), folder],
        ];
        for args in refused {
            assert_eq!(code(args), USAGE, "{args:?}");
        }
    }
}
