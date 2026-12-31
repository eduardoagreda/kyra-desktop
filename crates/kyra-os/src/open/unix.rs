//! `open` on macOS, `xdg-open` elsewhere.

use std::io;
use std::process::Command;
use std::thread;

const OPENER: &str = if cfg!(target_os = "macos") {
    "/usr/bin/open"
} else {
    "xdg-open"
};

pub(super) fn open_address(url: &str) -> io::Result<()> {
    let mut opener = Command::new(OPENER).arg(url).spawn()?;
    // Collected whenever it ends: without a desktop to ask, `xdg-open` stays until the browser is closed.
    thread::spawn(move || opener.wait());
    Ok(())
}
