//! Limits of time, close from another thread, who is at the other end, and a name already taken.
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::*;

#[derive(Clone, Copy)]
struct End(HANDLE);
unsafe impl Send for End {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn listen(name: &str) -> Result<End, u32> {
    unsafe {
        let mut sd = null_mut();
        // Only the owner; nothing is inherited.
        let sddl = wide("D:P(A;;GA;;;OW)");
        assert!(ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, null_mut()) != 0);
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
        let h = CreateNamedPipeW(
            wide(name).as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            4096,
            4096,
            0,
            &sa,
        );
        if h == INVALID_HANDLE_VALUE { Err(GetLastError()) } else { Ok(End(h)) }
    }
}
fn connect(name: &str) -> Result<End, u32> {
    unsafe {
        let h = CreateFileW(wide(name).as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, null(), OPEN_EXISTING, FILE_FLAG_OVERLAPPED, null_mut());
        if h == INVALID_HANDLE_VALUE { Err(GetLastError()) } else { Ok(End(h)) }
    }
}

/// One read or write that ends by itself, at its limit, or when another thread cancels it.
fn act(end: End, buf: &mut [u8], write: bool, limit: Option<Duration>) -> Result<u32, u32> {
    unsafe {
        let mut o: OVERLAPPED = std::mem::zeroed();
        o.hEvent = CreateEventW(null(), 1, 0, null());
        let len = buf.len() as u32;
        let began = if write {
            WriteFile(end.0, buf.as_ptr(), len, null_mut(), &mut o)
        } else {
            ReadFile(end.0, buf.as_mut_ptr(), len, null_mut(), &mut o)
        };
        let failed = GetLastError();
        if began == 0 && failed != ERROR_IO_PENDING {
            CloseHandle(o.hEvent);
            return Err(failed);
        }
        let mut timed_out = false;
        if WaitForSingleObject(o.hEvent, limit.map_or(INFINITE, |d| d.as_millis() as u32)) == WAIT_TIMEOUT {
            timed_out = true;
            CancelIoEx(end.0, &o);
        }
        let mut n = 0;
        let ok = GetOverlappedResult(end.0, &o, &mut n, 1);
        let error = GetLastError();
        CloseHandle(o.hEvent);
        match (ok != 0, timed_out) {
            (true, _) => Ok(n),
            (false, true) => Err(WAIT_TIMEOUT),
            (false, false) => Err(error),
        }
    }
}

pub fn main() {
    let name = format!(r"\\.\pipe\kyra-trial-{}", std::process::id());
    let server = listen(&name).expect("listen");
    println!("RESULT pipe second owner of the name: {:?} (5 is access denied)", listen(&name).err());
    let client = connect(&name).expect("connect");
    let (mut a, mut b) = (0, 0);
    unsafe {
        println!("connected: {} {}", ConnectNamedPipe(server.0, null_mut()), GetLastError());
        GetNamedPipeClientProcessId(server.0, &mut a);
        GetNamedPipeServerProcessId(client.0, &mut b);
    }
    println!("RESULT pipe other end: client told={} server told={}", a == std::process::id(), b == std::process::id());

    let mut buf = [0u8; 64];
    let start = Instant::now();
    let r = act(client, &mut buf, false, Some(Duration::from_millis(300)));
    println!("RESULT pipe read limit: {r:?} after {} ms (258 is the limit)", start.elapsed().as_millis());
    act(server, &mut b"hello".to_vec(), true, None).expect("write");
    let r = act(client, &mut buf, false, Some(Duration::from_millis(300)));
    println!("RESULT pipe after a limit it still reads: {r:?} {:?}", String::from_utf8_lossy(&buf[..5]));

    let start = Instant::now();
    let r = act(client, &mut vec![b'x'; 1 << 20], true, Some(Duration::from_millis(300)));
    println!("RESULT pipe write limit, nobody reads: {r:?} after {} ms", start.elapsed().as_millis());

    // A read and a write under way at once on the same end, and closed from another thread.
    let reading = std::thread::spawn(move || (act(client, &mut [0u8; 64], false, None), Instant::now()));
    std::thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    unsafe { CancelIoEx(client.0, null()) };
    let (r, at) = reading.join().unwrap();
    println!("RESULT pipe close from another thread: {r:?} after {} ms (995 is cancelled)", (at - start).as_millis());

    let reading = std::thread::spawn(move || act(client, &mut [0u8; 64], false, None));
    std::thread::sleep(Duration::from_millis(200));
    unsafe {
        DisconnectNamedPipe(server.0);
        CloseHandle(server.0);
    }
    println!("RESULT pipe the other end went away: {:?}", reading.join().unwrap());
}
