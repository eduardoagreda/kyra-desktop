//! Where Kyra keeps its state on disk.

use std::env;
use std::path::PathBuf;

/// `$KYRA_HOME`, else `~/Library/Application Support/Kyra`.
pub fn kyra_home() -> PathBuf {
    if let Some(home) = env::var_os("KYRA_HOME") {
        return PathBuf::from(home);
    }
    let user_home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    user_home.join("Library/Application Support/Kyra")
}
