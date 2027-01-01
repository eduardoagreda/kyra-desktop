//! Where a session is: the folder and program of its terminal, and the git checkout around that folder.

mod git;

use crate::sessions::status::Scanner;
use std::path::PathBuf;

pub use git::{git_place, parse_gitdir_file, parse_head, Head};
pub use kyra_os::processes::{
    descendants, phys_footprint, process_cwd, process_name, process_table, ProcessEntry,
};

/// The folder a shell says it is in with `OSC 9;9`, the sequence of Windows Terminal: where Windows does not tell it,
/// the prompt does. Output comes in pieces cut anywhere; one sequence of at most a few KiB is held.
pub struct FolderScanner(Scanner);

impl Default for FolderScanner {
    fn default() -> Self {
        Self(Scanner::new(b"9;9;"))
    }
}

impl FolderScanner {
    /// The last folder said in `data` that is a whole path of a folder that is there. Anything a program prints can
    /// say one, so nothing else is believed.
    pub fn feed(&mut self, data: &[u8]) -> Option<PathBuf> {
        let mut said = None;
        self.0.feed(data, |body| {
            let folder = folder_of(body).filter(|folder| folder.is_absolute() && folder.is_dir());
            said = folder.or(said.take());
        });
        said
    }
}

/// The path in the body of the sequence, which may be quoted. None on another computer or a device (`\\server\…`):
/// only looking whether it is there would send this account's sign-in to whoever a printed line names.
fn folder_of(body: &[u8]) -> Option<PathBuf> {
    let text = std::str::from_utf8(body).ok()?;
    let text = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(text);
    let separator = |c| c == Some('\\') || c == Some('/');
    let mut start = text.chars();
    let remote = separator(start.next()) && separator(start.next());
    (!text.is_empty() && !remote).then(|| PathBuf::from(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(folder: &str) -> Vec<u8> {
        format!("\x1b]9;9;{folder}\x1b\\").into_bytes()
    }

    #[test]
    fn a_folder_said_in_pieces_is_the_lanes_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("José Pérez");
        std::fs::create_dir(&folder).expect("folder");
        let text = folder.to_str().expect("a path in UTF-8");
        for written in [text.to_owned(), format!("\"{text}\"")] {
            let before = b"$ cd\r\n\x1b]0;title\x07".as_slice();
            let output = [before, &said(&written), b"$ "].concat();
            for cut in 0..=output.len() {
                let mut scanner = FolderScanner::default();
                let first = scanner.feed(&output[..cut]);
                let second = scanner.feed(&output[cut..]);
                assert_eq!(second.or(first), Some(folder.clone()), "cut at {cut}");
            }
        }
    }

    #[test]
    fn a_path_is_read_as_the_shell_writes_it() {
        for folder in ["C:/Users/José Pérez", r"C:\Users\José Pérez"] {
            assert_eq!(folder_of(folder.as_bytes()), Some(PathBuf::from(folder)));
        }
    }

    #[test]
    fn only_a_folder_that_is_there_and_on_this_computer_is_believed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("file");
        std::fs::write(&file, "").expect("file");
        let gone = dir.path().join("gone");
        let mut scanner = FolderScanner::default();
        for wrong in [
            "",
            "src",
            gone.to_str().expect("UTF-8"),
            file.to_str().expect("UTF-8"),
        ] {
            assert_eq!(scanner.feed(&said(wrong)), None, "{wrong}");
        }
        for remote in [r"\\server\share", "//server/share", r"\\?\C:\"] {
            assert_eq!(folder_of(remote.as_bytes()), None, "{remote}");
        }
        // One too long is dropped whole.
        let good = dir.path().to_str().expect("UTF-8");
        let long = format!("{good}{}", "/.".repeat(4096));
        assert_eq!(scanner.feed(&said(&long)), None);
        // The last that holds, of several in one piece.
        let both = [said(good), said("src")].concat();
        assert_eq!(scanner.feed(&both), Some(dir.path().to_path_buf()));
    }
}
