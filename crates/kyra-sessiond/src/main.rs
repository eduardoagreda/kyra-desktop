//! `kyra-sessiond serve`: composition root only.

use anyhow::{bail, Result};
use kyra_sessiond::ipc::{serve, Instance};
use kyra_sessiond::paths::kyra_home;
use kyra_sessiond::persistence::{preserve_previous, snapshot_path, write_snapshot};
use kyra_sessiond::sessions::Registry;
use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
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
        bail!("usage: kyra-sessiond serve");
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
    serve(&instance, registry)?;
    Ok(())
}
