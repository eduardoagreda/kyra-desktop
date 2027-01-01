//! Named pipes. An operation is overlapped, so that a read and a write go on at once, and so that it can be given up
//! at its limit or when the stream is closed.

use super::BindError;
use crate::win::{self, Access};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::SE_KERNEL_OBJECT;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    GetNamedPipeServerProcessId, WaitNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES,
};
use windows_sys::Win32::System::Threading::{
    SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// What each direction of a pipe holds before a write waits for a read.
const BUFFER: u32 = 64 * 1024;
/// How long to wait for a listener that is there but has no instance free.
const BUSY_LIMIT: Duration = Duration::from_secs(5);

/// One end of a pipe. Its clones share it, and its limits, as the clones of a Unix socket do.
#[derive(Debug, Clone)]
pub(super) struct Socket(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    /// `None` once closed, which is when the other end is told. An operation holds the lock for as long as it runs.
    pipe: RwLock<Option<OwnedHandle>>,
    /// Set by `close`: whatever runs or starts after gives up.
    closed: OwnedHandle,
    accepted: bool,
    read_limit: Mutex<Option<Duration>>,
    write_limit: Mutex<Option<Duration>>,
}

/// The name of an address and the instance nobody has connected to yet: while there is one, nobody else takes the name.
#[derive(Debug)]
pub(super) struct Accepting {
    name: Vec<u16>,
    next: Mutex<OwnedHandle>,
}

impl Socket {
    fn new(pipe: OwnedHandle, accepted: bool) -> io::Result<Socket> {
        Ok(Socket(Arc::new(Shared {
            pipe: RwLock::new(Some(pipe)),
            closed: win::event()?,
            accepted,
            read_limit: Mutex::new(None),
            write_limit: Mutex::new(None),
        })))
    }

    pub(super) fn try_clone(&self) -> io::Result<Socket> {
        Ok(self.clone())
    }

    pub(super) fn set_read_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        set_limit(&self.0.read_limit, limit)
    }

    pub(super) fn set_write_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        set_limit(&self.0.write_limit, limit)
    }

    /// Runs one overlapped operation on the pipe to its end: `None` if the stream is closed, else the bytes it moved.
    /// `begin` starts it, on the handle and the `OVERLAPPED` it is given.
    ///
    /// # Safety
    /// `begin` starts at most one operation, with that `OVERLAPPED`, on a buffer that outlives this call.
    unsafe fn run(
        &self,
        limit: &Mutex<Option<Duration>>,
        begin: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
    ) -> io::Result<Option<u32>> {
        let limit = *limit.lock().unwrap_or_else(PoisonError::into_inner);
        let pipe = self.0.pipe.read().unwrap_or_else(PoisonError::into_inner);
        let closed = self.0.closed.as_raw_handle();
        // SAFETY: a wait of no time on an event this value owns.
        if unsafe { WaitForSingleObject(closed, 0) } == WAIT_OBJECT_0 {
            return Ok(None);
        }
        let Some(pipe) = pipe.as_ref() else {
            return Ok(None);
        };
        // SAFETY: the caller's `begin` and buffer, on an open handle that the lock keeps open.
        unsafe { overlapped(pipe.as_raw_handle(), Some(closed), limit, begin) }
    }
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let length = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let into = buf.as_mut_ptr();
        // SAFETY: one `ReadFile` into `buf`, which is borrowed until `run` has returned.
        let done = unsafe {
            self.run(&self.0.read_limit, |pipe, state| {
                ReadFile(pipe, into, length, null_mut(), state)
            })
        };
        match done {
            Ok(count) => Ok(count.unwrap_or(0) as usize),
            Err(error) if is_hung_up(&error) => Ok(0),
            Err(error) => Err(error),
        }
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // A write of nothing would reach the other end as a read of nothing, which means the end.
        if buf.is_empty() {
            return Ok(0);
        }
        // No more than the pipe holds at a time, so that the limit is on each such piece, not on how long all of a
        // large write takes to pass. A piece ends only when all of it was taken: the limit also ends a write to a peer
        // that takes some of its bytes and not all.
        let length = u32::try_from(buf.len()).unwrap_or(u32::MAX).min(BUFFER);
        let from = buf.as_ptr();
        // SAFETY: one `WriteFile` from `buf`, which is borrowed until `run` has returned.
        let done = unsafe {
            self.run(&self.0.write_limit, |pipe, state| {
                WriteFile(pipe, from, length, null_mut(), state)
            })
        };
        match done {
            Ok(Some(count)) => Ok(count as usize),
            Ok(None) => Err(io::ErrorKind::BrokenPipe.into()),
            Err(error) if is_hung_up(&error) => Err(io::ErrorKind::BrokenPipe.into()),
            Err(error) => Err(error),
        }
    }

    /// What was written is in the pipe already. `FlushFileBuffers` would wait for the other end to read it.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Starts an operation with `begin` and waits until it ends by itself, its `limit` passes or `stop` is set; in the
/// last two cases it is cancelled. `None` if `stop` ended it. It never returns with the operation still under way.
///
/// # Safety
/// `handle` stays open for the call, and `begin` starts at most one operation on it, with the `OVERLAPPED` given, on a
/// buffer that outlives the call.
unsafe fn overlapped(
    handle: HANDLE,
    stop: Option<HANDLE>,
    limit: Option<Duration>,
    begin: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
) -> io::Result<Option<u32>> {
    let done = win::event()?;
    // SAFETY: all zeroes is an `OVERLAPPED` that has not started.
    let mut state: OVERLAPPED = unsafe { std::mem::zeroed() };
    state.hEvent = done.as_raw_handle();
    if begin(handle, &mut state) == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            return Err(error);
        }
    }
    let waited_on = [state.hEvent, stop.unwrap_or(null_mut())];
    let count = if stop.is_some() { 2 } else { 1 };
    // SAFETY: the first `count` handles are open events.
    let woke = unsafe { WaitForMultipleObjects(count, waited_on.as_ptr(), 0, milliseconds(limit)) };
    if woke != WAIT_OBJECT_0 {
        // SAFETY: cancels only the operation started with `state`. It may have ended in between, which is no harm.
        unsafe { CancelIoEx(handle, &state) };
    }
    let mut moved = 0;
    // SAFETY: waits (`1`) until the system is done with `state` and the buffer, cancelled or not: both may be freed
    // only after this call returns.
    let ended = unsafe { GetOverlappedResult(handle, &state, &mut moved, 1) };
    let error = io::Error::last_os_error();
    // What a read got before its cancellation took effect is given. A write cut short may have been read in part all
    // the same, without the system counting it: after one that ran out of time the stream is of no use.
    if ended != 0 || (woke != WAIT_OBJECT_0 && moved > 0) {
        return Ok(Some(moved));
    }
    match woke {
        WAIT_OBJECT_0 => Err(error),
        WAIT_TIMEOUT => Err(io::ErrorKind::TimedOut.into()),
        _ if woke == WAIT_OBJECT_0 + 1 => Ok(None),
        _ => Err(error),
    }
}

/// `limit` as a wait takes it. Part of a millisecond counts as a whole one: 0 would not wait at all.
fn milliseconds(limit: Option<Duration>) -> u32 {
    limit.map_or(INFINITE, |limit| {
        u32::try_from(limit.as_nanos().div_ceil(1_000_000))
            .map_or(INFINITE - 1, |ms| ms.min(INFINITE - 1))
    })
}

fn set_limit(of: &Mutex<Option<Duration>>, limit: Option<Duration>) -> io::Result<()> {
    // As the standard library does for a socket.
    if limit == Some(Duration::ZERO) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    *of.lock().unwrap_or_else(PoisonError::into_inner) = limit;
    Ok(())
}

fn is_hung_up(error: &io::Error) -> bool {
    error.raw_os_error().is_some_and(|code| {
        [ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED].contains(&(code as u32))
    })
}

/// A unit of UTF-16 in lower case, where that is one unit too; a half of a surrogate pair is left. It is close to what
/// Windows does with the capitals of a name, and is not the table it does it by.
fn lower(unit: u16) -> u16 {
    let Some(written) = char::from_u32(unit.into()) else {
        return unit;
    };
    let mut lower = written.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) => u16::try_from(u32::from(one)).unwrap_or(unit),
        _ => unit,
    }
}

/// The pipe for `address`, one for each account and address. The same file written another way, with other slashes or
/// other capitals, is the same address.
fn pipe_name(account: &str, address: &Path) -> io::Result<String> {
    let path: Vec<u8> = std::path::absolute(address)?
        .as_os_str()
        .encode_wide()
        .flat_map(|unit| lower(unit).to_le_bytes())
        .collect();
    // FNV-1a. Every build of Kyra has to arrive at the same name, which the standard hasher does not promise.
    let hash = account
        .bytes()
        .chain([0])
        .chain(path)
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    Ok(format!(r"\\.\pipe\kyra-{hash:016x}"))
}

fn name_of(address: &Path) -> io::Result<Vec<u16>> {
    win::wide(pipe_name(win::own_account()?, address)?)
}

/// Refuses a server that runs as another account: anyone may take a name that is free.
fn same_account(server: &str, own: &str) -> io::Result<()> {
    if server != own {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "another account listens on this address",
        ));
    }
    Ok(())
}

/// The pipe behind `client` belongs to this account, or an error. The owner is that of whoever made the name, which
/// every instance of it shares; the number of the process that serves it could be another's by the time it is asked.
fn check_owner(client: &OwnedHandle) -> io::Result<()> {
    let owner = win::owner_of(client.as_raw_handle(), SE_KERNEL_OBJECT)
        // What may not be asked is not known to be of this account.
        .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
    same_account(&owner, win::own_account()?)
}

pub(super) fn connect(address: &Path) -> io::Result<Socket> {
    let name = name_of(address)?;
    let deadline = Instant::now() + BUSY_LIMIT;
    let pipe = loop {
        // SAFETY: `name` ends in NUL; the handle is new. The server may learn who connects, not act as them.
        let opened = unsafe {
            win::owned(CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            ))
        };
        match opened {
            Ok(pipe) => break pipe,
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {}
            Err(error) => return Err(error),
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "whoever listens took no connection",
            ));
        }
        // 0 would ask for the pipe's own default. A failure shows in the next attempt to open.
        // SAFETY: `name` ends in NUL.
        unsafe { WaitNamedPipeW(name.as_ptr(), (left.as_millis() as u32).max(1)) };
    };
    check_owner(&pipe)?;
    Socket::new(pipe, false)
}

pub(super) fn close(socket: &Socket) -> io::Result<()> {
    // SAFETY: an event this value owns. Set first, so that operations under way let go of the pipe.
    win::check(unsafe { SetEvent(socket.0.closed.as_raw_handle()) })?;
    let mut pipe = socket
        .0
        .pipe
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    // Closing the handle is what tells the other end; what was written before stays for it to read.
    *pipe = None;
    Ok(())
}

pub(super) fn peer_pid(socket: &Socket) -> Option<u32> {
    let pipe = socket.0.pipe.read().unwrap_or_else(PoisonError::into_inner);
    let pipe = pipe.as_ref()?.as_raw_handle();
    let mut pid = 0;
    // SAFETY: `pid` outlives the call, on a handle the lock keeps open.
    let told = unsafe {
        if socket.0.accepted {
            GetNamedPipeClientProcessId(pipe, &mut pid)
        } else {
            GetNamedPipeServerProcessId(pipe, &mut pid)
        }
    };
    (told != 0 && pid > 0).then_some(pid)
}

/// An instance of the pipe `name`, closed to other computers and, with `Access::own`, to other accounts. The `first`
/// one fails if the name is taken.
fn instance(name: &[u16], first: bool, access: &Access) -> io::Result<OwnedHandle> {
    let attributes = access.attributes();
    let first = if first {
        FILE_FLAG_FIRST_PIPE_INSTANCE
    } else {
        0
    };
    // SAFETY: `name` ends in NUL and `attributes` lives, with `access`, through the call; the handle is new.
    unsafe {
        win::owned(CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | first,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            &attributes,
        ))
    }
}

pub(super) fn bind(address: &Path) -> Result<Accepting, BindError> {
    name_of(address)
        .and_then(|name| {
            let next = Mutex::new(instance(&name, true, &Access::own()?)?);
            Ok(Accepting { name, next })
        })
        .map_err(|source| BindError::Failed {
            doing: "bind",
            source,
        })
}

pub(super) fn accept(listener: &Accepting) -> io::Result<Socket> {
    let mut next = listener.next.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: `ConnectNamedPipe` takes no buffer, and `next` keeps the handle open.
    let connected = unsafe {
        overlapped(next.as_raw_handle(), None, None, |pipe, state| {
            ConnectNamedPipe(pipe, state)
        })
    };
    if let Err(error) = connected {
        // A client may come before this call, and may even have left already: it is a connection all the same, whose
        // reads end.
        let code = error.raw_os_error().map(|code| code as u32);
        if !matches!(code, Some(ERROR_PIPE_CONNECTED | ERROR_NO_DATA)) {
            return Err(error);
        }
    }
    // The next instance is made before this one is handed over, so the name is never free.
    match Access::own().and_then(|access| instance(&listener.name, false, &access)) {
        Ok(fresh) => Socket::new(std::mem::replace(&mut *next, fresh), true),
        Err(error) => {
            // This one has to go on listening: the client is turned away.
            // SAFETY: `next` keeps the handle open.
            unsafe { DisconnectNamedPipe(next.as_raw_handle()) };
            Err(error)
        }
    }
}

pub(super) fn is_peer_gone(error: &io::Error) -> bool {
    is_hung_up(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::{Listener, Stream};
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_NOT_ENOUGH_MEMORY, ERROR_OPERATION_ABORTED,
    };

    #[test]
    fn a_client_refuses_a_server_of_another_account() {
        let own = "S-1-5-21-1-2-3-1001";
        same_account(own, own).expect("the same");
        let error = same_account("S-1-5-21-1-2-3-1002", own).expect_err("another");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_name_is_one_for_each_account_and_address() {
        let name = |account, address| pipe_name(account, Path::new(address)).expect("name");
        let one = name("S-1-5-1", r"C:\Users\Ana\Kyra\sessiond.sock");
        assert!(one.starts_with(r"\\.\pipe\kyra-"), "{one}");
        assert_eq!(one, name("S-1-5-1", "c:/users/ana/kyra/sessiond.sock"));
        assert_ne!(one, name("S-1-5-2", r"C:\Users\Ana\Kyra\sessiond.sock"));
        assert_ne!(one, name("S-1-5-1", r"C:\Users\Ana\Other\sessiond.sock"));
    }

    #[test]
    fn capitals_beyond_ascii_are_the_same_address_and_a_plain_one_keeps_its_name() {
        let name = |address| pipe_name("S-1-5-1", Path::new(address)).expect("name");
        assert_eq!(name(r"C:\Users\José\s"), name(r"C:\USERS\JOSÉ\S"));
        // The app and the service may be of different builds: this may not change.
        assert_eq!(
            name(r"C:\Users\Ana\Kyra\sessiond.sock"),
            r"\\.\pipe\kyra-8caa6b69b33b0058"
        );
    }

    #[test]
    fn only_its_account_may_open_a_pipe() {
        let name =
            win::wide(format!(r"\\.\pipe\kyra-test-dacl-{}", std::process::id())).expect("name");
        let pipe = instance(&name, true, &Access::own().expect("own")).expect("pipe");
        let owner = win::owner_of(pipe.as_raw_handle(), SE_KERNEL_OBJECT).expect("owner");
        assert_eq!(owner, win::own_account().expect("account"));
        win::tests::assert_of_this_account_alone(&win::tests::access_list_of_handle(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
        ));
    }

    /// Stands for one of another account: it belongs to the administrators and lets anyone in. Making it takes an
    /// elevated process, as CI's runner is.
    #[test]
    fn a_name_another_account_holds_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let address = dir.path().join("s");
        let access = Access::described("O:BAD:(A;;GA;;;WD)").expect("access");
        let name = name_of(&address).expect("name");
        let _theirs = instance(&name, true, &access).expect("their pipe");
        let error = Stream::connect(&address).expect_err("not ours");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        let error = Listener::bind(&address).expect_err("taken");
        assert!(
            matches!(error, BindError::Failed { doing: "bind", .. }),
            "{error:?}"
        );
    }

    #[test]
    fn a_part_of_a_millisecond_is_waited_as_a_whole_one() {
        assert_eq!(milliseconds(None), INFINITE);
        assert_eq!(milliseconds(Some(Duration::from_nanos(1))), 1);
        assert_eq!(milliseconds(Some(Duration::from_millis(2))), 2);
        assert_eq!(milliseconds(Some(Duration::from_micros(2001))), 3);
        assert_eq!(milliseconds(Some(Duration::MAX)), INFINITE - 1);
    }

    #[test]
    fn one_write_takes_no_more_than_the_pipe_holds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let address = dir.path().join("s");
        let listener = Listener::bind(&address).expect("bind");
        let mut near = Stream::connect(&address).expect("connect");
        let _far = listener.accept().expect("accept");
        near.set_write_timeout(Some(Duration::from_secs(2)))
            .expect("limit");
        let written = near.write(&vec![0; 1 << 20]).expect("write");
        assert_eq!(written, BUFFER as usize);
    }

    #[test]
    fn only_a_hung_up_peer_counts_as_gone() {
        let error = |code: u32| io::Error::from_raw_os_error(code as i32);
        for code in [ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED] {
            assert!(is_peer_gone(&error(code)), "{code}");
        }
        for code in [
            ERROR_ACCESS_DENIED,
            ERROR_NOT_ENOUGH_MEMORY,
            ERROR_OPERATION_ABORTED,
        ] {
            assert!(!is_peer_gone(&error(code)), "{code}");
        }
        assert!(!is_peer_gone(&io::Error::other("no code")));
    }
}
