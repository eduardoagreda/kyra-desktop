//! The folder typed in "New terminal", as the daemon must receive it.

use std::path::{Path, PathBuf};

/// `~` and `~/…` become `home`; any other path (`~user` included) passes through unchanged.
pub fn expand_home(cwd: &Path, home: &Path) -> PathBuf {
    match cwd.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => cwd.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/Users/x";

    fn expanded(cwd: &str) -> PathBuf {
        expand_home(Path::new(cwd), Path::new(HOME))
    }

    #[test]
    fn a_bare_tilde_is_home() {
        assert_eq!(expanded("~"), PathBuf::from("/Users/x"));
    }

    #[test]
    fn a_tilde_slash_path_is_under_home() {
        assert_eq!(expanded("~/code/kyra"), PathBuf::from("/Users/x/code/kyra"));
    }

    #[test]
    fn absolute_relative_and_other_tilde_paths_are_unchanged() {
        assert_eq!(expanded("/abs/dir"), PathBuf::from("/abs/dir"));
        assert_eq!(expanded("relative"), PathBuf::from("relative"));
        assert_eq!(expanded("~other/dir"), PathBuf::from("~other/dir"));
        assert_eq!(expanded("dir/~"), PathBuf::from("dir/~"));
    }
}
