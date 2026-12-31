use std::mem::{size_of, zeroed};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::*;

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(h: HANDLE, class: i32, info: *mut u8, len: u32, needed: *mut u32) -> i32;
}

pub struct Proc {
    pub pid: u32,
    pub depth: usize,
    pub exe: String,
    pub line: Option<String>,
}

fn table() -> Vec<(u32, u32, String)> {
    let mut rows = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        let mut e: PROCESSENTRY32W = zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e);
        while more != 0 {
            let end = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(260);
            rows.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..end])));
            more = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    rows
}

/// When it began, in units of 100 ns.
fn began(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let (mut a, mut b, mut c, mut d) = (zeroed::<FILETIME>(), zeroed(), zeroed(), zeroed());
        let ok = GetProcessTimes(h, &mut a, &mut b, &mut c, &mut d);
        CloseHandle(h);
        (ok != 0).then_some((a.dwHighDateTime as u64) << 32 | a.dwLowDateTime as u64)
    }
}

/// ProcessCommandLineInformation (60): a UNICODE_STRING followed by its text.
fn command_line(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u64; 9000];
        let mut needed = 0;
        let status = NtQueryInformationProcess(h, 60, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut needed);
        CloseHandle(h);
        if status < 0 {
            return None;
        }
        let bytes = *(buf.as_ptr() as *const u16) as usize;
        let text = *(buf.as_ptr().cast::<u8>().add(8) as *const *const u16);
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(text, bytes / 2)))
    }
}

/// Only the ones younger than their parent: a number may have been given again.
pub fn below(root: u32) -> Vec<Proc> {
    let rows = table();
    let (mut found, mut next) = (Vec::new(), vec![(root, 0)]);
    while let Some((parent, depth)) = next.pop() {
        for (pid, ppid, exe) in &rows {
            if *ppid == parent && *pid != parent && began(*pid) >= began(parent) {
                found.push(Proc { pid: *pid, depth: depth + 1, exe: exe.clone(), line: command_line(*pid) });
                next.push((*pid, depth + 1));
            }
        }
    }
    found
}

pub fn end_all(root: u32) -> Vec<u32> {
    let mut ended = Vec::new();
    for _ in 0..20 {
        let left = below(root);
        if left.is_empty() {
            break;
        }
        for p in left {
            unsafe {
                let h = OpenProcess(PROCESS_TERMINATE, 0, p.pid);
                if !h.is_null() {
                    if TerminateProcess(h, 1) != 0 {
                        ended.push(p.pid);
                    }
                    CloseHandle(h);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    ended
}

/// Everything begun from a program, whoever its parent is now. It ends nothing by itself.
pub struct Job(HANDLE);
impl Job {
    pub fn around(pid: u32) -> Job {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            println!("job around the shell: {}", AssignProcessToJobObject(job, h) != 0);
            CloseHandle(h);
            Job(job)
        }
    }
    pub fn members(&self) -> Vec<Proc> {
        let mut buf = vec![0usize; 1026];
        let ids = unsafe {
            QueryInformationJobObject(self.0, JobObjectBasicProcessIdList, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, std::ptr::null_mut());
            let n = *(buf.as_ptr().cast::<u32>().add(1)) as usize;
            buf[1..1 + n].to_vec()
        };
        let rows = table();
        ids.iter()
            .map(|id| {
                let pid = *id as u32;
                let row = rows.iter().find(|r| r.0 == pid);
                let (ppid, exe) = row.map_or((0, String::new()), |r| (r.1, r.2.clone()));
                Proc { pid, depth: ppid as usize, exe, line: command_line(pid) }
            })
            .collect()
    }
}
