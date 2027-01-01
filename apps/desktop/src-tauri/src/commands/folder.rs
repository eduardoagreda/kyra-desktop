//! The folder typed in "New terminal", as the daemon must receive it: absolute whenever home is known.

use std::path::{Component, Path, PathBuf};

/// The person's home folder; `None` when the system does not say one.
pub fn user_home() -> Option<PathBuf> {
    std::env::var_os(HOME_VARIABLE)
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// What names the home folder.
pub const HOME_VARIABLE: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// What to say when [`HOME_VARIABLE`] is not there.
pub const NO_HOME: &str = if cfg!(windows) {
    "the home folder is not set (HOME; USERPROFILE on Windows)"
} else {
    "HOME is not set"
};

/// Trimmed; `~`/`~/…` and any other relative path resolve against `home`; `.`/`..` are folded lexically.
/// Without a home a relative path stays relative, and the daemon refuses it.
pub fn resolve_folder(typed: &Path, home: Option<&Path>) -> PathBuf {
    let text = typed.to_string_lossy();
    let trimmed = Path::new(text.trim());
    let Some(home) = home else {
        return trimmed.to_path_buf();
    };
    let joined = match trimmed.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => home.join(trimmed),
    };
    normalize(&joined)
}

/// Folds `.` and `..` without touching the disk; `..` never climbs above the root.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/Users/x";

    fn resolved(typed: &str) -> PathBuf {
        resolve_folder(Path::new(typed), Some(Path::new(HOME)))
    }

    #[test]
    fn a_tilde_folder_is_under_home() {
        assert_eq!(resolved("~"), PathBuf::from("/Users/x"));
        assert_eq!(resolved("~/code/kyra"), PathBuf::from("/Users/x/code/kyra"));
    }

    #[test]
    fn a_relative_folder_is_resolved_against_home() {
        assert_eq!(
            resolved("Documents/Sites/kyra"),
            PathBuf::from("/Users/x/Documents/Sites/kyra")
        );
        assert_eq!(resolved("~other/dir"), PathBuf::from("/Users/x/~other/dir"));
    }

    #[cfg(unix)]
    #[test]
    fn dot_and_dot_dot_are_normalized_lexically() {
        // Compared as text: `PathBuf` equality ignores `.` components, the lane would not.
        let text = |typed: &str| resolved(typed).to_string_lossy().into_owned();
        assert_eq!(text("../y"), "/Users/y");
        assert_eq!(text("~/a/./b/../c"), "/Users/x/a/c");
        assert_eq!(text("./docs/."), "/Users/x/docs");
        assert_eq!(text("/tmp/./w/.."), "/tmp");
        assert_eq!(text("/../.."), "/");
    }

    #[test]
    fn an_absolute_folder_passes_unchanged() {
        assert_eq!(resolved("/abs/dir"), PathBuf::from("/abs/dir"));
    }

    #[test]
    fn surrounding_spaces_are_trimmed_before_resolving() {
        assert_eq!(resolved(" ~/x "), PathBuf::from("/Users/x/x"));
        assert_eq!(resolved("  /abs/dir\n"), PathBuf::from("/abs/dir"));
        assert_eq!(resolved(" docs "), PathBuf::from("/Users/x/docs"));
    }

    #[test]
    fn without_a_home_a_relative_folder_stays_relative_for_the_daemon_to_refuse() {
        assert_eq!(
            resolve_folder(Path::new(" ~/x "), None),
            PathBuf::from("~/x")
        );
        assert_eq!(
            resolve_folder(Path::new("docs"), None),
            PathBuf::from("docs")
        );
    }
}
