//! `CreateProcessW`, naming the handles the program inherits: the standard library passes on every handle that may be
//! inherited.

use crate::win::{self, command_line, environment};
use crate::{failed, private};
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::null;
use windows_sys::Win32::Foundation::{
    SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, WaitForSingleObject, CREATE_NEW_PROCESS_GROUP, CREATE_UNICODE_ENVIRONMENT,
    DETACHED_PROCESS, EXTENDED_STARTUPINFO_PRESENT, INFINITE, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

#[derive(Debug)]
pub(super) struct Program {
    process: OwnedHandle,
    pid: u32,
}

impl Program {
    pub(super) fn id(&self) -> u32 {
        self.pid
    }
}

/// `program` is a path: it is not looked for in `PATH`.
pub(super) fn start(
    program: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    log: &Path,
) -> io::Result<Program> {
    let log = private::open_append(log).map_err(failed("open"))?;
    let nothing = File::open("NUL").map_err(failed("open"))?;
    spawn(program, args, env, &nothing, &log).map_err(failed("start"))
}

pub(super) fn wait(program: &mut Program) -> io::Result<()> {
    // SAFETY: a handle this value owns.
    match unsafe { WaitForSingleObject(program.process.as_raw_handle(), INFINITE) } {
        WAIT_OBJECT_0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn spawn(
    program: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    input: &File,
    output: &File,
) -> io::Result<Program> {
    let application = win::wide(program)?;
    let mut line = command_line(program.as_os_str(), args)?;
    let environment = environment(std::env::vars_os(), env)?;
    // Only what the list below names is inherited, and it has to be inheritable.
    let inherited: [HANDLE; 2] = [input.as_raw_handle(), output.as_raw_handle()];
    for handle in inherited {
        // SAFETY: a handle one of the two files owns.
        win::check(unsafe {
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)
        })?;
    }
    let mut attributes = win::Attributes::new(1)?;
    attributes.naming(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited)?;
    // SAFETY: all zeroes is a `STARTUPINFOEXW` and a `PROCESS_INFORMATION` with nothing in them.
    let (mut startup, mut made): (STARTUPINFOEXW, PROCESS_INFORMATION) =
        unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = inherited[0];
    startup.StartupInfo.hStdOutput = inherited[1];
    startup.StartupInfo.hStdError = inherited[1];
    startup.lpAttributeList = attributes.list();
    // SAFETY: the strings end in NUL, the environment in two, and `line` may be written to; `attributes`, the array
    // it names and the files outlive the call.
    win::check(unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            DETACHED_PROCESS
                | CREATE_NEW_PROCESS_GROUP
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            environment.as_ptr().cast(),
            null(),
            // From the whole of it: the system reads past `StartupInfo`, as the flag above says.
            (&raw const startup).cast(),
            &mut made,
        )
    })?;
    // SAFETY: the call succeeded, so both handles are new and have no other owner.
    let (process, _thread) = unsafe { (win::owned(made.hProcess)?, win::owned(made.hThread)?) };
    Ok(Program {
        process,
        pid: made.dwProcessId,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

    /// The arguments a program reads out of `line`.
    fn taken_apart(line: &[u16]) -> Vec<String> {
        let mut count = 0;
        // SAFETY: `line` ends in NUL; the array and its strings are read while they live, and freed once.
        unsafe {
            let array = CommandLineToArgvW(line.as_ptr(), &mut count);
            assert!(!array.is_null());
            let args = std::slice::from_raw_parts(array, count as usize)
                .iter()
                .map(|&arg| {
                    let length = (0..).take_while(|&at| *arg.add(at) != 0).count();
                    String::from_utf16_lossy(std::slice::from_raw_parts(arg, length))
                })
                .collect();
            LocalFree(array.cast());
            args
        }
    }

    #[test]
    fn a_program_reads_back_each_argument() {
        let program = r"C:\Program Files\Kyra\kyra.exe";
        let args = [
            "serve",
            "",
            "with space",
            r#"say "yes""#,
            r"C:\Users\José Pérez\",
            r"ends\",
            r#"\""#,
            "tab\there",
        ];
        let line = command_line(OsStr::new(program), &args).expect("line");
        let read = taken_apart(&line);
        assert_eq!(read[0], program);
        assert_eq!(read[1..], args);
    }

    #[test]
    fn an_added_variable_takes_the_place_of_one_with_other_capitals() {
        let current = [("Path", "old"), ("b", "2")].map(|(k, v)| (k.into(), v.into()));
        let block =
            environment(current.into_iter(), &[("PATH", OsStr::new("new"))]).expect("block");
        assert_eq!(String::from_utf16_lossy(&block), "b=2\0PATH=new\0\0");
    }
}
