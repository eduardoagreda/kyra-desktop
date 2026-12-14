//! `kyra-sessiond serve`: composition root only.

use anyhow::{bail, Result};
use kyra_sessiond::ipc::{serve, Instance};
use kyra_sessiond::paths::kyra_home;
use kyra_sessiond::sessions::Registry;
use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kyra-sessiond: {error:#}");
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
    serve(&instance, Registry::new())?;
    Ok(())
}
