//! Owner-only files the app keeps in its own folders, replaced whole or not at all.

use anyhow::{Context, Result};
use kyra_os::private;
use std::path::Path;

/// Writes `bytes` as `dir/name` through a 0600 temp file that is fsynced and renamed over the old one, so a crash
/// leaves one whole file. Creates `dir` (0700) when it is missing.
pub fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    private::create_folder(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    private::replace(dir, name, bytes).map_err(|error| {
        let (step, cause) = kyra_os::step_of(error);
        let cause = anyhow::Error::new(cause);
        match step {
            Some("write") => {
                let tmp = dir.join(format!("{name}.tmp"));
                cause.context(format!("cannot write {}", tmp.display()))
            }
            Some("rename") => cause.context(format!("cannot replace {name}")),
            _ => cause,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn failure(dir: &Path, name: &str) -> (String, String) {
        let error = write_atomic(dir, name, b"x").expect_err("fails");
        (error.to_string(), format!("{error:#}"))
    }

    #[test]
    fn a_failed_write_says_which_step_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir(dir.path().join("a.tmp")).expect("in the way");
        let (short, long) = failure(dir.path(), "a");
        let tmp = dir.path().join("a.tmp");
        assert_eq!(short, format!("cannot write {}", tmp.display()));
        assert!(long.starts_with(&format!("{short}: ")), "{long}");
        // The number of the system's error for "it is a folder".
        #[cfg(unix)]
        assert!(long.ends_with("(os error 21)"), "{long}");

        fs::create_dir(dir.path().join("b")).expect("in the way");
        let (short, long) = failure(dir.path(), "b");
        assert_eq!(short, "cannot replace b");
        assert!(long.starts_with("cannot replace b: "), "{long}");
        #[cfg(unix)]
        assert!(long.ends_with("(os error 21)"), "{long}");

        fs::write(dir.path().join("file"), "").expect("file");
        let under = dir.path().join("file/inner");
        let (short, _) = failure(&under, "c");
        assert_eq!(short, format!("cannot create {}", under.display()));
    }
}
