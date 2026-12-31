//! Where Kyra keeps its state on disk.

use std::env;
use std::path::PathBuf;

/// `$KYRA_HOME`, else `~/Library/Application Support/Kyra`; on Linux `$XDG_DATA_HOME/kyra`, else
/// `~/.local/share/kyra`; on Windows `%LOCALAPPDATA%\Kyra`. The app works it out the same way.
pub fn kyra_home() -> PathBuf {
    if let Some(home) = env::var_os("KYRA_HOME") {
        return PathBuf::from(home);
    }
    if cfg!(target_os = "windows") {
        let data = env::var_os("LOCALAPPDATA").map(PathBuf::from);
        // Without it the folder is relative, which the service refuses.
        return data.unwrap_or_default().join("Kyra");
    }
    let user_home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    if cfg!(target_os = "macos") {
        return user_home.join("Library/Application Support/Kyra");
    }
    // The standard says to ignore a relative one.
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|data| data.is_absolute())
        .unwrap_or_else(|| user_home.join(".local/share"))
        .join("kyra")
}
