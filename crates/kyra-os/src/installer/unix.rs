//! No installer here changes files under a running Kyra.

use super::Program;
use std::io;
use std::path::Path;

pub(super) fn ask(_: u32, _: Program, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(super) fn kill(_: u32, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
