//! `CreateProcessW`, naming the handles the program inherits: the standard library passes on every handle that may be
//! inherited.

use crate::{failed, private, win};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
    UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NEW_PROCESS_GROUP,
    CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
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
    let mut attributes = Attributes::naming(&inherited)?;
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

/// The list of attributes that says which handles the program inherits.
struct Attributes<'a> {
    /// The system's own structure, of a size it says; words, for its alignment.
    room: Vec<usize>,
    /// The list points at the handles.
    _handles: &'a [HANDLE],
}

impl<'a> Attributes<'a> {
    fn naming(handles: &'a [HANDLE]) -> io::Result<Attributes<'a>> {
        let mut size = 0;
        // SAFETY: with no list the call only says the size, and fails saying so.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size) };
        let mut room = vec![0_usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: `room` is at least as long as the call above asked.
        win::check(unsafe {
            InitializeProcThreadAttributeList(room.as_mut_ptr().cast(), 1, 0, &mut size)
        })?;
        let mut attributes = Attributes {
            room,
            _handles: handles,
        };
        // SAFETY: an initialized list; the handles live as long as it does.
        win::check(unsafe {
            UpdateProcThreadAttribute(
                attributes.list(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                null_mut(),
                null(),
            )
        })?;
        Ok(attributes)
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.room.as_mut_ptr().cast()
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: an initialized list, taken apart once.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

/// The one string a Windows program is given, which it takes apart again by the rules of the C runtime: each argument
/// with a space or a quote goes between quotes, and the backslashes before a quote are doubled.
fn command_line(program: &OsStr, args: &[&str]) -> io::Result<Vec<u16>> {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    // The program's own name is read without escapes, and no file name has a quote.
    let mut line = vec![QUOTE];
    line.extend(program.encode_wide());
    line.push(QUOTE);
    for arg in args {
        line.push(u16::from(b' '));
        let quoted = arg.is_empty() || arg.contains([' ', '\t', '"']);
        if quoted {
            line.push(QUOTE);
        }
        let mut backslashes = 0;
        for unit in arg.encode_utf16() {
            if unit == QUOTE {
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
            }
            backslashes = if unit == BACKSLASH {
                backslashes + 1
            } else {
                0
            };
            line.push(unit);
        }
        if quoted {
            line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
            line.push(QUOTE);
        }
    }
    if line.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    line.push(0);
    Ok(line)
}

/// The variables of `current` with those of `added`, as a block of `name=value`, each ended by NUL, and one more NUL.
/// A name is the same whatever its capitals, and the system wants them in order.
fn environment(
    current: impl Iterator<Item = (OsString, OsString)>,
    added: &[(&str, &OsStr)],
) -> io::Result<Vec<u16>> {
    let added = added
        .iter()
        .map(|&(name, value)| (OsString::from(name), value.to_os_string()));
    let mut variables = BTreeMap::new();
    for (name, value) in current.chain(added) {
        let key = name.to_string_lossy().to_uppercase();
        variables.insert(key, (name, value));
    }
    let mut block = Vec::new();
    for (name, value) in variables.into_values() {
        let mut entry = name;
        entry.push("=");
        entry.push(value);
        block.extend(win::wide(entry)?);
    }
    block.push(0);
    Ok(block)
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
