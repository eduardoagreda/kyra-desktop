//! Unix domain sockets.

use super::BindError;
use std::fs;
use std::io;
use std::net::Shutdown;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

pub(super) type Socket = UnixStream;
pub(super) type Accepting = UnixListener;

/// macOS `sun_path` holds 104 bytes including the NUL.
const MAX_SOCKET_PATH: usize = 103;

pub(super) fn connect(address: &Path) -> io::Result<UnixStream> {
    UnixStream::connect(address)
}

pub(super) fn close(stream: &UnixStream) -> io::Result<()> {
    stream.shutdown(Shutdown::Both)
}

pub(super) fn bind(address: &Path) -> Result<UnixListener, BindError> {
    if address.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(BindError::TooLong {
            max: MAX_SOCKET_PATH,
        });
    }
    let failed = |doing| move |source| BindError::Failed { doing, source };
    match fs::remove_file(address) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(failed("remove stale")(e)),
    }
    let listener = UnixListener::bind(address).map_err(failed("bind"))?;
    fs::set_permissions(address, fs::Permissions::from_mode(0o600)).map_err(failed("chmod"))?;
    Ok(listener)
}

pub(super) fn accept(listener: &UnixListener) -> io::Result<UnixStream> {
    listener.accept().map(|(stream, _)| stream)
}

pub(super) fn is_peer_gone(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EINVAL | libc::ENOTCONN | libc::EPIPE)
    )
}
