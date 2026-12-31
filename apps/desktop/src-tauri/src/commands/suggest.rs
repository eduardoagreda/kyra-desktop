//! Folder suggestions for the "New terminal" field: existing folders under what was typed, like Tab in a shell.

use super::folder::{resolve_folder, user_home};
use std::io;
use std::path::{is_separator, Path};

/// At most this many suggestions reach the dropdown.
pub const MAX_SUGGESTIONS: usize = 20;

/// The names of `dir`'s entries that pass `keep` and are folders, symlinks to folders included.
pub type ListFolders<'a> = dyn Fn(&Path, &dyn Fn(&str) -> bool) -> io::Result<Vec<String>> + 'a;

/// Splits `typed` at its last separator, `/` and on Windows `\` too: the parent (resolved like S14) is listed, the
/// tail is the prefix. Each suggestion is the typed parent, as spelled, plus a matching folder name and the
/// separator typed last, `/` when none was.
/// Hidden folders only when the prefix starts with `.`; case-insensitive; sorted; capped; never an error.
pub fn suggestions(typed: &str, home: Option<&Path>, list: &ListFolders<'_>) -> Vec<String> {
    let typed = typed.trim_start();
    let (parent_text, prefix) = match typed.rfind(is_separator) {
        Some(slash) => typed.split_at(slash + 1),
        None => ("", typed),
    };
    let parent = resolve_folder(Path::new(parent_text), home);
    if !parent.is_absolute() {
        return Vec::new();
    }
    let wanted = prefix.to_lowercase();
    let keep = |name: &str| {
        (prefix.starts_with('.') || !name.starts_with('.'))
            && name.to_lowercase().starts_with(&wanted)
    };
    let Ok(mut matches) = list(&parent, &keep) else {
        return Vec::new();
    };
    matches.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    matches.truncate(MAX_SUGGESTIONS);
    let separator = parent_text.chars().next_back().unwrap_or('/');
    matches
        .into_iter()
        .map(|name| format!("{parent_text}{name}{separator}"))
        .collect()
}

/// The real reader: UTF-8 entry names kept by `keep` whose target (symlinks followed) is a folder.
pub fn list_folders(dir: &Path, keep: &dyn Fn(&str) -> bool) -> io::Result<Vec<String>> {
    list_folders_with(dir, keep, &|path| {
        std::fs::metadata(path).is_ok_and(|meta| meta.is_dir())
    })
}

/// Stats only the names `keep` accepts: the stat is the slow part on a network folder.
fn list_folders_with(
    dir: &Path,
    keep: &dyn Fn(&str) -> bool,
    is_dir: &dyn Fn(&Path) -> bool,
) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if keep(&name) && is_dir(&entry.path()) {
            names.push(name);
        }
    }
    Ok(names)
}

#[tauri::command]
pub async fn folder_suggestions(input: String) -> Vec<String> {
    let home = user_home();
    tauri::async_runtime::spawn_blocking(move || {
        suggestions(&input, home.as_deref(), &list_folders)
    })
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// A fake home: `Documents/{Sites,Other}` folders plus whatever `extra` adds.
    fn home_with(extra: impl FnOnce(&Path)) -> TempDir {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join("Documents/Sites")).unwrap();
        fs::create_dir_all(home.path().join("Documents/Other")).unwrap();
        extra(home.path());
        home
    }

    fn suggest(home: &TempDir, typed: &str) -> Vec<String> {
        suggestions(typed, Some(home.path()), &list_folders)
    }

    #[test]
    fn a_tilde_prefix_suggests_only_the_matching_folder() {
        let home = home_with(|_| {});
        assert_eq!(suggest(&home, "~/Documents/Si"), vec!["~/Documents/Sites/"]);
    }

    #[test]
    fn matching_ignores_case() {
        let home = home_with(|_| {});
        assert_eq!(suggest(&home, "~/Documents/si"), vec!["~/Documents/Sites/"]);
    }

    #[test]
    fn hidden_folders_only_when_the_prefix_starts_with_a_dot() {
        let home = home_with(|h| fs::create_dir(h.join(".config")).unwrap());
        assert_eq!(suggest(&home, "~/"), vec!["~/Documents/"]);
        assert_eq!(suggest(&home, "~/.c"), vec!["~/.config/"]);
    }

    #[test]
    fn files_are_never_suggested() {
        let home = home_with(|h| fs::write(h.join("Documents/Simple.txt"), "x").unwrap());
        assert_eq!(suggest(&home, "~/Documents/Si"), vec!["~/Documents/Sites/"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_typed_with_the_bars_of_windows_is_completed_with_them() {
        assert!(suggestions(r"C:\Us", None, &list_folders).contains(&r"C:\Users\".to_string()));
        let home = home_with(|_| {});
        assert_eq!(suggest(&home, r"~\"), vec![r"~\Documents\"]);
        assert_eq!(
            suggest(&home, r"~\Documents\Si"),
            vec![r"~\Documents\Sites\"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_to_a_folder_is_suggested() {
        let home = home_with(|h| {
            std::os::unix::fs::symlink(h.join("Documents/Sites"), h.join("Documents/SiLink"))
                .unwrap();
            fs::write(h.join("file"), "x").unwrap();
            std::os::unix::fs::symlink(h.join("file"), h.join("Documents/SiFile")).unwrap();
        });
        assert_eq!(
            suggest(&home, "~/Documents/Si"),
            vec!["~/Documents/SiLink/", "~/Documents/Sites/"]
        );
    }

    #[test]
    fn at_most_twenty_sorted_ignoring_case() {
        let home = home_with(|h| {
            for i in 0..25 {
                let name = if i % 2 == 0 {
                    format!("p{i:02}")
                } else {
                    format!("P{i:02}")
                };
                fs::create_dir(h.join(name)).unwrap();
            }
        });
        let got = suggest(&home, "~/p");
        let expected: Vec<String> = (0..20)
            .map(|i| {
                if i % 2 == 0 {
                    format!("~/p{i:02}/")
                } else {
                    format!("~/P{i:02}/")
                }
            })
            .collect();
        assert_eq!(got.len(), 20);
        assert_eq!(got, expected);
    }

    #[test]
    fn a_relative_input_keeps_its_relative_spelling() {
        let home = home_with(|_| {});
        assert_eq!(suggest(&home, "Documents/Si"), vec!["Documents/Sites/"]);
    }

    #[test]
    fn a_trailing_slash_lists_every_child_folder() {
        let home = home_with(|_| {});
        assert_eq!(
            suggest(&home, "~/Documents/"),
            vec!["~/Documents/Other/", "~/Documents/Sites/"]
        );
    }

    #[test]
    fn a_missing_parent_gives_an_empty_list() {
        let home = home_with(|_| {});
        assert_eq!(suggest(&home, "~/Nope/Si"), Vec::<String>::new());
    }

    #[test]
    fn an_existing_parent_in_the_same_tree_reaches_the_listing() {
        let home = home_with(|_| {});
        assert_eq!(suggest(&home, "~/Documents/S").len(), 1);
    }

    #[test]
    fn only_names_matching_the_prefix_are_checked_for_being_a_folder() {
        let home = home_with(|h| {
            fs::write(h.join("Documents/Zeta.txt"), "x").unwrap();
            fs::create_dir(h.join("Documents/.Si")).unwrap();
        });
        let checks = std::cell::Cell::new(0);
        let counting = |path: &Path| {
            checks.set(checks.get() + 1);
            path.is_dir()
        };
        let list =
            |dir: &Path, keep: &dyn Fn(&str) -> bool| list_folders_with(dir, keep, &counting);
        let got = suggestions("~/Documents/Si", Some(home.path()), &list);
        assert_eq!(got, vec!["~/Documents/Sites/"]);
        assert_eq!(checks.get(), 1);
    }
}
