//! `kyra-sessiond serve`: composition root only. `open` and `entry` are the public entry (`entry.rs`), and `installer`
//! is what the installer of Windows runs (`installer.rs`).

use anyhow::{bail, Context, Result};
use kyra_sessiond::ipc::{serve, Instance};
use kyra_sessiond::paths::kyra_home;
use kyra_sessiond::persistence::{preserve_previous, snapshot_path, write_snapshot};
use kyra_sessiond::sessions::Registry;
use kyra_sessiond::shutdown::on_sigterm;
use std::env;
use std::ffi::{OsStr, OsString};
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let first = args.next();
    match first.as_deref().and_then(OsStr::to_str) {
        Some(word @ ("open" | "entry")) => {
            // Rewritten, an argument would open a lane with another text than the one meant.
            let Ok(rest) = args
                .map(OsString::into_string)
                .collect::<Result<Vec<_>, _>>()
            else {
                eprintln!("kyra-sessiond: an argument is not valid Unicode");
                return ExitCode::from(2);
            };
            return kyra_sessiond::entry::run(word, &rest);
        }
        // Its folder as the system wrote it.
        Some("installer") => {
            return kyra_sessiond::installer::run(&args.collect::<Vec<_>>());
        }
        _ => {}
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            kyra_sessiond::daemon_log!("{error:#}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<()> {
    if env::args().nth(1).as_deref() != Some("serve") {
        bail!("usage: kyra-sessiond serve | entry | open (see docs/lane-entry.md)");
    }
    let home = kyra_home();
    if !home.is_absolute() {
        bail!("Kyra home must be an absolute path, got {}", home.display());
    }
    let instance = Instance::acquire(&home)?;
    if let Err(error) = preserve_previous(&home) {
        kyra_sessiond::daemon_log!(
            "cannot preserve {}: {error}",
            snapshot_path(&home).display()
        );
    }
    let registry = Registry::new();
    let snapshot_home = home.clone();
    registry.on_change(Box::new(move |sessions| {
        if let Err(error) = write_snapshot(&snapshot_home, &sessions) {
            kyra_sessiond::daemon_log!(
                "cannot write {}: {error}",
                snapshot_path(&snapshot_home).display()
            );
        }
    }));
    let last_words = Arc::clone(&registry);
    on_sigterm(move || last_words.publish()).context("cannot watch for SIGTERM")?;
    serve(&instance, registry)?;
    Ok(())
}
