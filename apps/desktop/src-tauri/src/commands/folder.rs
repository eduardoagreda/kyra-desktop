//! The folder typed in "New terminal", as the daemon must receive it.

use std::path::{Path, PathBuf};

/// `~` and `~/…` become `home`; any other path (`~user` included) passes through unchanged.
pub fn expand_home(cwd: &Path, home: &Path) -> PathBuf {
    match cwd.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => cwd.to_path_buf(),
    }
}

/// The folder a new terminal starts in: trimmed, `~` expanded, and absolute or refused with the user-facing text.
pub fn resolve_folder(typed: &Path, home: Option<&Path>) -> Result<PathBuf, String> {
    let text = typed.to_string_lossy();
    let trimmed = Path::new(text.trim());
    let expanded = match home {
        Some(home) => expand_home(trimmed, home),
        None => trimmed.to_path_buf(),
    };
    if expanded.is_absolute() {
        Ok(expanded)
    } else {
        Err(format!("Folder must be a full path: {}", trimmed.display()))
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

    fn resolved(typed: &str) -> Result<PathBuf, String> {
        resolve_folder(Path::new(typed), Some(Path::new(HOME)))
    }

    #[test]
    fn surrounding_spaces_are_trimmed_before_the_tilde_is_expanded() {
        assert_eq!(resolved(" ~/x "), Ok(PathBuf::from("/Users/x/x")));
        assert_eq!(resolved("  /abs/dir\n"), Ok(PathBuf::from("/abs/dir")));
    }

    #[test]
    fn a_full_path_and_a_tilde_path_are_accepted() {
        assert_eq!(resolved("/abs/dir"), Ok(PathBuf::from("/abs/dir")));
        assert_eq!(resolved("~"), Ok(PathBuf::from("/Users/x")));
    }

    #[test]
    fn a_relative_folder_is_refused_naming_what_was_typed() {
        assert_eq!(resolved("tmp"), Err("Folder must be a full path: tmp".to_string()));
        assert_eq!(resolved(" src/x "), Err("Folder must be a full path: src/x".to_string()));
        assert_eq!(resolved("~other/dir"), Err("Folder must be a full path: ~other/dir".to_string()));
    }

    #[test]
    fn without_a_home_a_tilde_folder_is_refused() {
        assert_eq!(
            resolve_folder(Path::new("~/x"), None),
            Err("Folder must be a full path: ~/x".to_string())
        );
    }
}
