//! A terminal of Windows (ConPTY): a console of the system between a program and whoever reads and types.

use crate::job::Job;
use crate::processes::windows::end_process;
use crate::win::{self, command_line, environment};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{
    ClosePseudoConsole, CreatePseudoConsole, ResizePseudoConsole, SetConsoleCtrlHandler, COORD,
    HPCON,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, WaitForSingleObject, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_JOB_LIST,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

/// Where is the cursor, and the answer that it is at the start.
const QUESTION: &[u8] = b"\x1b[6n";
const ANSWER: &[u8] = b"\x1b[1;1R";

/// What to start in a terminal.
pub struct Command<'a> {
    /// A path, taken from `cwd` if it is not whole, or a name looked for in the `PATH` the program gets. Not a `.cmd`
    /// or `.bat` file.
    pub program: &'a str,
    pub args: &'a [String],
    pub cwd: &'a Path,
    /// Variables of this process the program must not see, whatever their capitals.
    pub unset: &'a [&'a str],
    /// Set in this order: of two with a name, the later one is what the program sees.
    pub env: &'a [(&'a str, &'a str)],
    pub cols: u16,
    pub rows: u16,
}

/// A program and the console it runs in. The console is closed when the program ends, and when this is let go.
pub struct Console {
    pseudo: Arc<Mutex<Option<Pseudo>>>,
    process: OwnedHandle,
    pid: u32,
    job: Job,
    output: Mutex<Option<PipeReader>>,
    input: Arc<Mutex<PipeWriter>>,
    writer_taken: AtomicBool,
}

impl Console {
    pub fn spawn(command: &Command) -> io::Result<Console> {
        let (their_input, input) = io::pipe()?;
        let (output, their_output) = io::pipe()?;
        let pseudo = Pseudo::new(command.cols, command.rows, &their_input, &their_output)?;
        // The console has its own copies; with these open, the output would not end with it.
        drop((their_input, their_output));
        let job = Job::new()?;
        // The service is in a group of its own, where Ctrl+C is ignored, and a program would take that from it.
        // SAFETY: no handler; the call only says that Ctrl+C is heard again.
        unsafe { SetConsoleCtrlHandler(None, 0) };
        let (process, pid) = start(command, &pseudo, &job)?;
        let console = Console {
            pseudo: Arc::new(Mutex::new(Some(pseudo))),
            process,
            pid,
            job,
            output: Mutex::new(Some(output)),
            input: Arc::new(Mutex::new(input)),
            writer_taken: AtomicBool::new(false),
        };
        console.close_when_it_ends()?;
        Ok(console)
    }

    /// A console outlives its program, and its output goes on while it does: it is closed here, so that the reader
    /// gets to the end, also when something the program started still holds the console.
    fn close_when_it_ends(&self) -> io::Result<()> {
        let process = self.process.try_clone()?;
        let pseudo = Arc::clone(&self.pseudo);
        thread::Builder::new().spawn(move || {
            // SAFETY: a handle this thread owns.
            unsafe { WaitForSingleObject(process.as_raw_handle(), INFINITE) };
            lock(&pseudo).take();
        })?;
        Ok(())
    }

    /// What the console shows. It has to be read while the program runs, and is given once.
    pub fn reader(&self) -> io::Result<Reader> {
        let pipe = lock(&self.output)
            .take()
            .ok_or_else(|| io::Error::other("the reader was taken"))?;
        Ok(Reader {
            pipe,
            answers: Some(Arc::clone(&self.input)),
            greeting: Greeting::default(),
            ready: VecDeque::new(),
        })
    }

    /// What is typed, as a terminal sends it, or as `as_keys` writes it. Given once.
    pub fn writer(&self) -> io::Result<Writer> {
        if self.writer_taken.swap(true, Ordering::SeqCst) {
            return Err(io::Error::other("the writer was taken"));
        }
        Ok(Writer(Arc::clone(&self.input)))
    }

    /// Nothing to do once the console is closed.
    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        match lock(&self.pseudo).as_ref() {
            // SAFETY: an open console, which the lock keeps from being closed meanwhile.
            Some(pseudo) => result(unsafe { ResizePseudoConsole(pseudo.0, size(cols, rows)) }),
            None => Ok(()),
        }
    }

    /// Closes the console: every program in it is told, as when its window is closed. It does not wait for them.
    pub fn close(&self) {
        lock(&self.pseudo).take();
    }

    /// Ends the program, and nothing else; nothing to do if it is gone.
    pub fn end(&self) -> io::Result<()> {
        end_process(self.process.as_raw_handle())
    }

    /// Blocks until the program ends; its exit code.
    pub fn wait(&self) -> io::Result<u32> {
        let process = self.process.as_raw_handle();
        // SAFETY: a handle this value owns.
        if unsafe { WaitForSingleObject(process, INFINITE) } != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        let mut code = 0;
        // SAFETY: as above; `code` outlives the call.
        win::check(unsafe { GetExitCodeProcess(process, &mut code) })?;
        Ok(code)
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The numbers of the program and of everything it started that still runs.
    pub fn members(&self) -> Vec<u32> {
        self.job.members()
    }
}

impl Drop for Console {
    /// The thread that waits for the program holds the console too, so it is closed here. The program then ends, and
    /// that thread with it.
    fn drop(&mut self) {
        self.close();
    }
}

/// The console itself.
struct Pseudo(HPCON);

impl Pseudo {
    fn new(cols: u16, rows: u16, input: &PipeReader, output: &PipeWriter) -> io::Result<Pseudo> {
        let mut console = 0;
        // No flags: with `PSEUDOCONSOLE_INHERIT_CURSOR` it waits to be told where the cursor is.
        // SAFETY: two open ends of pipes, and `console` outlives the call.
        result(unsafe {
            CreatePseudoConsole(
                size(cols, rows),
                input.as_raw_handle(),
                output.as_raw_handle(),
                0,
                &mut console,
            )
        })?;
        Ok(Pseudo(console))
    }
}

impl Drop for Pseudo {
    /// Before Windows 11 24H2 the closing waits until the last output is read, so it has a thread of its own, which
    /// holds no lock and which nobody waits for: the reader goes on and ends, or is dropped and breaks the pipe. With
    /// no thread to be had, the console stays until this process ends: blocking here could be for ever.
    fn drop(&mut self) {
        let console = self.0;
        // SAFETY: a console this value owns, closed once.
        let _ = thread::Builder::new().spawn(move || unsafe { ClosePseudoConsole(console) });
    }
}

/// Creates the process in the console and in the job, from its first instruction.
fn start(command: &Command, pseudo: &Pseudo, job: &Job) -> io::Result<(OwnedHandle, u32)> {
    let added: Vec<(&str, &OsStr)> = command
        .env
        .iter()
        .map(|&(name, value)| (name, OsStr::new(value)))
        .collect();
    let inherited = std::env::vars_os().filter(|(name, _)| {
        !command
            .unset
            .iter()
            .any(|unset| name.eq_ignore_ascii_case(unset))
    });
    let takes_path = command
        .unset
        .iter()
        .any(|unset| unset.eq_ignore_ascii_case("PATH"));
    let path = added
        .iter()
        .rev()
        .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
        .map(|&(_, value)| value.to_os_string())
        .or_else(|| std::env::var_os("PATH").filter(|_| !takes_path));
    let environment = environment(inherited, &added)?;
    let program = find(command.program, command.cwd, path)?;
    let application = win::wide(&program)?;
    let args: Vec<&str> = command.args.iter().map(String::as_str).collect();
    let mut line = command_line(program.as_os_str(), &args)?;
    let folder = win::wide(command.cwd)?;

    let jobs = [job.handle()];
    let mut attributes = win::Attributes::new(2)?;
    attributes.naming(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
    // SAFETY: the attribute is the console's handle itself, which `pseudo` keeps open through the call below.
    unsafe {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
            pseudo.0 as *const _,
            size_of::<HPCON>(),
        )?;
    }
    // SAFETY: all zeroes is a `STARTUPINFOEXW` and a `PROCESS_INFORMATION` with nothing in them.
    let (mut startup, mut made): (STARTUPINFOEXW, PROCESS_INFORMATION) =
        unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // Without these the program could be given those of this process, and write past its console.
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
    startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
    startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
    startup.lpAttributeList = attributes.list();
    // SAFETY: the strings end in NUL, the environment in two, and `line` may be written to; `attributes` and the
    // array it names outlive the call.
    win::check(unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
            environment.as_ptr().cast(),
            folder.as_ptr(),
            // From the whole of it: the system reads past `StartupInfo`, as the flag above says.
            (&raw const startup).cast(),
            &mut made,
        )
    })?;
    // SAFETY: the call succeeded, so both handles are new and have no other owner.
    let (process, _thread) = unsafe { (win::owned(made.hProcess)?, win::owned(made.hThread)?) };
    Ok((process, made.dwProcessId))
}

/// The file of `program`. A name is looked for in the whole folders of `path` alone, not in the folder this process
/// is in, which an empty or a relative entry would name.
fn find(program: &str, cwd: &Path, path: Option<OsString>) -> io::Result<PathBuf> {
    if is_batch(program) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a .cmd or .bat file is not started by itself: Windows would run it through cmd, which reads the \
             arguments its own way; run it from a shell",
        ));
    }
    if program.contains(['\\', '/']) {
        return Ok(cwd.join(program));
    }
    // `C:tool` is looked for in whatever folder this process has on that disk.
    if program.contains(':') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a program is said by its name or by its path",
        ));
    }
    // As it is if it has an ending, and as `.exe`: `python3.11` is a name, not a file.
    let mut exe = OsString::from(program);
    exe.push(".exe");
    let as_it_is = Path::new(program).extension().map(|_| program.into());
    let names: Vec<OsString> = as_it_is.into_iter().chain([exe]).collect();
    path.iter()
        .flat_map(std::env::split_paths)
        .filter(|folder| folder.is_absolute())
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .find(|file| file.is_file())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "program not found in PATH"))
}

/// Whether `program` is a `.cmd` or `.bat` file however it is written. What the system would open is judged: it takes
/// away `.`, `..` and the dots and spaces a name ends in, and reads what follows a `:` as a stream of that file.
fn is_batch(program: &str) -> bool {
    let opened = std::path::absolute(program).unwrap_or_else(|_| program.into());
    let name = opened.file_name().unwrap_or_default().to_string_lossy();
    let name = name.split(':').next().unwrap_or_default();
    let name = name.trim_end_matches(['.', ' ']).to_ascii_lowercase();
    name.ends_with(".cmd") || name.ends_with(".bat")
}

fn size(cols: u16, rows: u16) -> COORD {
    let within = |n: u16| i16::try_from(n.max(1)).unwrap_or(i16::MAX);
    COORD {
        X: within(cols),
        Y: within(rows),
    }
}

/// The error of a call that answers with an `HRESULT`.
fn result(code: i32) -> io::Result<()> {
    if code < 0 {
        return Err(io::Error::from_raw_os_error(code));
    }
    Ok(())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the console shows, but for its own question of where the cursor is, which is answered here: it shows nothing
/// until it is told, whether or not there is a window.
pub struct Reader {
    pipe: PipeReader,
    answers: Option<Arc<Mutex<PipeWriter>>>,
    greeting: Greeting,
    ready: VecDeque<u8>,
}

impl Read for Reader {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        loop {
            if !self.ready.is_empty() {
                return self.ready.read(into);
            }
            if self.greeting.over {
                return self.pipe.read(into);
            }
            let mut chunk = [0; 4096];
            let read = self.pipe.read(&mut chunk)?;
            if read == 0 {
                self.ready.extend(self.greeting.end());
                continue;
            }
            let (passed, asked) = self.greeting.hear(&chunk[..read]);
            self.ready.extend(passed);
            if let Some(input) = self.answers.as_ref().filter(|_| asked) {
                // A console that cannot be told is gone, and its output ends.
                let _ = lock(input).write_all(ANSWER);
            }
            if self.greeting.over {
                self.answers = None;
            }
        }
    }
}

/// The start of what a console shows: its modes, and perhaps its question. Text, a title or the question ends it, so
/// that a question a program asks later is left alone.
#[derive(Default)]
struct Greeting {
    /// The beginning of a sequence whose end has not come.
    held: Vec<u8>,
    over: bool,
}

impl Greeting {
    /// What of `chunk` to show, and whether the question was in it.
    fn hear(&mut self, chunk: &[u8]) -> (Vec<u8>, bool) {
        let mut heard = std::mem::take(&mut self.held);
        heard.extend_from_slice(chunk);
        let (mut shown, mut at, mut asked) = (Vec::new(), 0, false);
        while !self.over && at < heard.len() {
            match control_sequence(&heard[at..]) {
                Sequence::Whole(length) => {
                    let sequence = &heard[at..at + length];
                    at += length;
                    if sequence == QUESTION {
                        (asked, self.over) = (true, true);
                    } else {
                        shown.extend_from_slice(sequence);
                    }
                }
                Sequence::Begun => break,
                Sequence::Not => self.over = true,
            }
        }
        if self.over {
            shown.extend_from_slice(&heard[at..]);
        } else {
            self.held = heard.split_off(at);
        }
        (shown, asked)
    }

    /// What was held when the output ended.
    fn end(&mut self) -> Vec<u8> {
        self.over = true;
        std::mem::take(&mut self.held)
    }
}

enum Sequence {
    Whole(usize),
    Begun,
    Not,
}

/// Whether `bytes` begin with a control sequence, `ESC [ … letter`.
fn control_sequence(bytes: &[u8]) -> Sequence {
    /// No console writes a longer one at its start.
    const LONGEST: usize = 64;
    match bytes {
        [0x1b] => Sequence::Begun,
        [0x1b, b'[', rest @ ..] => match rest.iter().position(|b| !(0x20..=0x3f).contains(b)) {
            Some(at) if (0x40..=0x7e).contains(&rest[at]) => Sequence::Whole(at + 3),
            None if bytes.len() < LONGEST => Sequence::Begun,
            _ => Sequence::Not,
        },
        _ => Sequence::Not,
    }
}

/// Where what is typed goes.
pub struct Writer(Arc<Mutex<PipeWriter>>);

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        lock(&self.0).write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        lock(&self.0).flush()
    }
}

/// `text` as the keys of Windows' own input mode, which its console asks for: each unit of UTF-16 goes down and up.
/// Some of what a program is to read, such as the answer to whether its status is understood, arrives only so.
pub fn as_keys(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .map(|unit| format!("\x1b[0;0;{unit};1;0;1_\x1b[0;0;{unit};0;0;1_"))
        .collect::<String>()
        .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::{exists, process_name};
    use crate::stop::kill_hard;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_INPUT, STD_INPUT_HANDLE,
    };

    const PLENTY: Duration = Duration::from_secs(10);
    /// Where the program of `a_program_that_hears` writes what it read.
    const HEARD: &str = "KYRA_CONSOLE_HEARD";

    /// A terminal whose output is read on a thread of its own, so that no test waits for ever. Everything in it is
    /// ended when this is let go.
    struct Lane {
        console: Console,
        shown: Arc<Mutex<Vec<u8>>>,
        ended: mpsc::Receiver<()>,
    }

    impl Drop for Lane {
        fn drop(&mut self) {
            for pid in self.console.members() {
                let _ = kill_hard(pid);
            }
        }
    }

    impl Lane {
        fn open(program: &str, args: &[&str], env: &[(&str, &str)]) -> Lane {
            let args: Vec<String> = args.iter().map(ToString::to_string).collect();
            let console = Console::spawn(&Command {
                program,
                args: &args,
                cwd: &std::env::temp_dir(),
                unset: &[],
                env,
                cols: 80,
                rows: 24,
            })
            .expect("spawn");
            let (shown, ended) = collect(console.reader().expect("reader"));
            Lane {
                console,
                shown,
                ended,
            }
        }

        fn shown(&self) -> String {
            String::from_utf8_lossy(&lock(&self.shown)).into_owned()
        }

        fn shows(&self, text: &str) {
            wait_until(|| self.shown().contains(text), || self.shown());
        }

        fn exits_within(&self, time: Duration) -> bool {
            let time = time.as_millis() as u32;
            // SAFETY: a handle the console owns.
            let said = unsafe { WaitForSingleObject(self.console.process.as_raw_handle(), time) };
            said == WAIT_OBJECT_0
        }

        fn named(&self, name: &str) -> Vec<u32> {
            named(&self.console, name)
        }
    }

    /// The processes of `console` that are of the program `name`.
    fn named(console: &Console, name: &str) -> Vec<u32> {
        console
            .members()
            .into_iter()
            .filter(|&pid| process_name(pid).is_some_and(|n| n.eq_ignore_ascii_case(name)))
            .collect()
    }

    /// Ends these when it is let go, for a test whose console is gone by then.
    struct Ending(Vec<u32>);

    impl Drop for Ending {
        fn drop(&mut self) {
            for &pid in &self.0 {
                let _ = kill_hard(pid);
            }
        }
    }

    /// What `reader` gives, as it comes, and a word when it ends.
    fn collect(
        mut reader: impl Read + Send + 'static,
    ) -> (Arc<Mutex<Vec<u8>>>, mpsc::Receiver<()>) {
        let shown = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&shown);
        let (done, ended) = mpsc::channel();
        thread::spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(read @ 1..) = reader.read(&mut chunk) {
                lock(&sink).extend_from_slice(&chunk[..read]);
            }
            let _ = done.send(());
        });
        (shown, ended)
    }

    fn wait_until(done: impl Fn() -> bool, say: impl Fn() -> String) {
        let deadline = Instant::now() + PLENTY;
        while !done() {
            assert!(Instant::now() < deadline, "{:?}", say());
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Not a test by itself: the program the tests below run in a terminal. It reads keys as they come, until `!`.
    #[test]
    fn a_program_that_hears() {
        let Some(file) = std::env::var_os(HEARD) else {
            return;
        };
        // SAFETY: plain calls on the console this program was started in.
        win::check(unsafe {
            SetConsoleMode(
                GetStdHandle(STD_INPUT_HANDLE),
                ENABLE_VIRTUAL_TERMINAL_INPUT,
            )
        })
        .expect("mode");
        // Not `print!`, which the test harness keeps for itself.
        let mut out = io::stdout();
        out.write_all(b"LISTENING\r\n").expect("said");
        out.flush().expect("said");
        let (mut all, mut chunk) = (Vec::new(), [0; 1024]);
        while !all.contains(&b'!') {
            let read = io::stdin().read(&mut chunk).expect("read");
            if read == 0 {
                break;
            }
            all.extend_from_slice(&chunk[..read]);
            std::fs::write(&file, &all).expect("written");
        }
    }

    /// What a program reads when `typed` and then `!` are sent to it.
    fn heard(typed: &[u8]) -> String {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("heard");
        let me = std::env::current_exe().expect("this program");
        let lane = Lane::open(
            me.to_str().expect("a path in UTF-8"),
            &["--exact", "console::tests::a_program_that_hears"],
            &[(HEARD, file.to_str().expect("a path in UTF-8"))],
        );
        lane.shows("LISTENING");
        let mut writer = lane.console.writer().expect("writer");
        writer.write_all(typed).expect("typed");
        writer.write_all(b"!").expect("typed");
        let read = || std::fs::read(&file).unwrap_or_default();
        wait_until(
            || read().ends_with(b"!"),
            || String::from_utf8_lossy(&read()).into_owned(),
        );
        assert!(lane.exits_within(PLENTY), "the program ends");
        let mut all = String::from_utf8(read()).expect("UTF-8");
        all.pop();
        all
    }

    #[test]
    fn a_program_prints_though_nobody_answers_the_console() {
        let lane = Lane::open("cmd", &["/d", "/c", "echo", "kyra-prints"], &[]);
        lane.shows("kyra-prints");
        lane.ended.recv_timeout(PLENTY).expect("the output ends");
        assert!(!lane.shown().contains("\x1b[6n"), "{:?}", lane.shown());
        assert_eq!(lane.console.wait().expect("wait"), 0);
    }

    #[test]
    fn the_shell_is_in_the_job_from_its_first_instruction() {
        let ping = ["ping", "-n", "60", "127.0.0.1"];
        let mut args = vec!["/d", "/c", "start", "/b"];
        args.extend(ping);
        args.push("&");
        args.extend(ping);
        let lane = Lane::open("cmd", &args, &[]);
        wait_until(|| lane.named("ping").len() == 2, || lane.shown());
        assert!(lane.console.members().contains(&lane.console.pid()));
    }

    #[test]
    fn the_output_ends_with_the_shell_though_a_program_keeps_the_console() {
        let lane = Lane::open(
            "cmd",
            &["/d", "/c", "start", "/b", "ping", "-n", "60", "127.0.0.1"],
            &[],
        );
        assert!(lane.exits_within(PLENTY), "the shell ends");
        lane.ended.recv_timeout(PLENTY).expect("the output ends");
    }

    #[test]
    fn keys_accents_and_a_paste_arrive_whole() {
        for typed in ["áñ€🫡", "\x1b[200~a\rb\x1b[201~"] {
            assert_eq!(heard(typed.as_bytes()), typed);
        }
    }

    #[test]
    fn the_status_answer_arrives_as_keys() {
        let answer = "\x1b]7501;?\x1b\\";
        assert_eq!(heard(&as_keys(answer)), answer);
    }

    #[test]
    fn a_unit_of_utf_16_goes_down_and_up() {
        assert_eq!(
            as_keys("é"),
            b"\x1b[0;0;233;1;0;1_\x1b[0;0;233;0;0;1_".to_vec()
        );
        // Outside the first plane there are two units, so four keys.
        assert_eq!(as_keys("🫡").iter().filter(|&&b| b == b'_').count(), 4);
    }

    #[test]
    fn closing_ends_the_shell_within_500_ms_and_leaves_what_was_started_apart() {
        let lane = Lane::open(
            "cmd",
            &["/d", "/k", "start", "/min", "ping", "-n", "60", "127.0.0.1"],
            &[],
        );
        wait_until(|| lane.named("ping").len() == 1, || lane.shown());
        let apart = lane.named("ping")[0];
        // Its prompt is up: the shell is past its start.
        lane.shows(">");
        lane.console.close();
        assert!(lane.exits_within(Duration::from_millis(500)));
        lane.ended.recv_timeout(PLENTY).expect("the output ends");
        thread::sleep(Duration::from_millis(300));
        assert!(exists(apart), "what was started apart goes on");
        // It is still in the job, which is how the lane's end of the test takes it away.
    }

    #[test]
    fn a_console_let_go_is_closed_and_leaves_what_was_started_apart() {
        let args = ["/d", "/k", "start", "/min", "ping", "-n", "60", "127.0.0.1"].map(String::from);
        let console = Console::spawn(&Command {
            program: "cmd",
            args: &args,
            cwd: &std::env::temp_dir(),
            unset: &[],
            env: &[],
            cols: 80,
            rows: 24,
        })
        .expect("spawn");
        let (shown, _ended) = collect(console.reader().expect("reader"));
        let said = || String::from_utf8_lossy(&lock(&shown)).into_owned();
        wait_until(|| named(&console, "ping").len() == 1, said);
        let (shell, apart) = (console.pid(), named(&console, "ping")[0]);
        let _ending = Ending(vec![shell, apart]);
        // Its prompt is up: the shell is past its start.
        wait_until(|| said().contains('>'), said);
        // Held on, as a session holds it: with no end of the input left open, the console would end by itself.
        let _writer = console.writer().expect("writer");
        // Also held by the thread that waits for the shell, for as long as that runs.
        let held = Arc::downgrade(&console.pseudo);
        drop(console);
        wait_until(|| !exists(shell), || "the shell goes on".to_owned());
        wait_until(|| held.strong_count() == 0, || "still waited".to_owned());
        assert!(exists(apart), "what was started apart goes on");
    }

    #[test]
    fn a_shell_that_stays_can_be_ended() {
        let lane = Lane::open("cmd", &["/d", "/k"], &[]);
        lane.console.end().expect("ended");
        assert_eq!(lane.console.wait().expect("wait"), 1);
        lane.console.end().expect("nothing to do for one gone");
    }

    #[test]
    fn ctrl_c_reaches_a_program_though_this_process_ignores_it() {
        // In a process of its own: that Ctrl+C is ignored is said of the whole process, and every other test that
        // opens a terminal takes it back.
        const ALONE: &str = "KYRA_CONSOLE_IGNORES";
        if std::env::var_os(ALONE).is_none() {
            let mut alone = crate::ended::Ended(
                std::process::Command::new(std::env::current_exe().expect("this program"))
                    .args([
                        "--exact",
                        "console::tests::ctrl_c_reaches_a_program_though_this_process_ignores_it",
                    ])
                    .env(ALONE, "1")
                    .spawn()
                    .expect("started"),
            );
            let deadline = Instant::now() + 4 * PLENTY;
            let status = loop {
                if let Some(status) = alone.0.try_wait().expect("asked") {
                    break status;
                }
                assert!(Instant::now() < deadline, "it did not end");
                thread::sleep(Duration::from_millis(20));
            };
            assert!(status.success(), "{status}");
            return;
        }
        // As the service does, which is started in a group of its own.
        // SAFETY: no handler; the call only says that Ctrl+C is ignored.
        win::check(unsafe { SetConsoleCtrlHandler(None, 1) }).expect("ignored");
        let args = ["-n", "60", "127.0.0.1"];

        // Started as `spawn` starts it, but for taking that back: it takes it from this process, and goes on.
        let (their_input, mut input) = io::pipe().expect("pipe");
        let (output, their_output) = io::pipe().expect("pipe");
        let pseudo = Pseudo::new(80, 24, &their_input, &their_output).expect("console");
        drop((their_input, their_output));
        let job = Job::new().expect("job");
        let owned = args.map(String::from);
        let ping = Command {
            program: "ping",
            args: &owned,
            cwd: &std::env::temp_dir(),
            unset: &[],
            env: &[],
            cols: 80,
            rows: 24,
        };
        let (process, pid) = start(&ping, &pseudo, &job).expect("start");
        let (shown, _ended) = collect(output);
        let said = || String::from_utf8_lossy(&lock(&shown)).into_owned();
        wait_until(|| said().contains("127.0.0.1"), said);
        input.write_all(b"\x03").expect("typed");
        // SAFETY: a handle this test owns.
        let after = unsafe { WaitForSingleObject(process.as_raw_handle(), 2000) };
        let _ = kill_hard(pid);
        assert_ne!(after, WAIT_OBJECT_0, "{}", said());

        let lane = Lane::open("ping", &args, &[]);
        lane.shows("127.0.0.1");
        lane.console
            .writer()
            .expect("writer")
            .write_all(b"\x03")
            .expect("typed");
        assert!(lane.exits_within(PLENTY), "{:?}", lane.shown());
    }

    #[test]
    fn variables_are_added_and_names_ignore_case() {
        let args = ["/d", "/c", "echo", "[%KYRA_A%][%kyra_b%]"].map(String::from);
        let console = Console::spawn(&Command {
            program: "cmd.exe",
            args: &args,
            cwd: &std::env::temp_dir(),
            unset: &[],
            env: &[("KYRA_A", "first"), ("kyra_a", "later"), ("Kyra_B", "b")],
            cols: 80,
            rows: 24,
        })
        .expect("spawn");
        let mut reader = console.reader().expect("reader");
        let (done, said) = mpsc::channel();
        thread::spawn(move || {
            let mut all = Vec::new();
            let _ = reader.read_to_end(&mut all);
            let _ = done.send(String::from_utf8_lossy(&all).into_owned());
        });
        let all = said.recv_timeout(PLENTY).expect("the output ends");
        assert!(all.contains("[later][b]"), "{all:?}");
    }

    #[test]
    fn a_name_that_is_nowhere_is_refused() {
        let error = find("kyra-no-such-program", Path::new("."), None).expect_err("found");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn only_whole_folders_of_the_path_are_looked_in() {
        // The tests run in the folder of this crate, so these are there for an empty or a relative entry to find.
        let here = Path::new(".");
        for (name, path) in [
            ("Cargo.toml", ";"),
            ("Cargo.toml", ";;"),
            ("lib.rs", "src;"),
        ] {
            let error = find(name, here, Some(path.into())).expect_err(path);
            assert_eq!(error.kind(), io::ErrorKind::NotFound, "{path}");
        }
        let dir = tempfile::tempdir().expect("dir");
        let tool = dir.path().join("tool.exe");
        std::fs::write(&tool, "").expect("written");
        let mut path = OsString::from(";;src;");
        path.push(dir.path());
        path.push(";");
        assert_eq!(find("tool", here, Some(path)).expect("found"), tool);
    }

    #[test]
    fn a_name_with_a_disk_and_no_folder_is_refused() {
        for program in ["C:tool", "c:cmd.exe"] {
            let path = std::env::var_os("PATH");
            let error = find(program, Path::new("."), path).expect_err(program);
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{program}");
        }
    }

    /// A command with the given arguments, and nothing of the caller's taken away but `unset`.
    fn command<'a>(args: &'a [String], unset: &'a [&'a str], cwd: &'a Path) -> Command<'a> {
        Command {
            program: "cmd",
            args,
            cwd,
            unset,
            env: &[],
            cols: 80,
            rows: 24,
        }
    }

    #[test]
    fn a_path_taken_away_is_not_looked_in() {
        let temp = std::env::temp_dir();
        let error = Console::spawn(&command(&[], &["path"], &temp))
            .err()
            .expect("found");
        assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
    }

    #[test]
    fn a_variable_taken_away_does_not_reach_the_program_whatever_its_capitals() {
        // Cargo gives it to its tests, and nothing gives it back to a program, as the number of processors is.
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let temp = std::env::temp_dir();
        let args = ["/d", "/c", "echo", "[%CARGO_MANIFEST_DIR%]"].map(String::from);
        let said = |unset: &[&str]| {
            let console = Console::spawn(&command(&args, unset, &temp)).expect("spawn");
            let (shown, ended) = collect(console.reader().expect("reader"));
            ended.recv_timeout(PLENTY).expect("the output ends");
            let all = String::from_utf8_lossy(&lock(&shown)).into_owned();
            all
        };
        let left = "[%CARGO_MANIFEST_DIR%]";
        let there = said(&[]);
        assert!(!there.contains(left), "{there:?}");
        let gone = said(&["cargo_manifest_dir"]);
        assert!(gone.contains(left), "{gone:?}");
    }

    #[test]
    fn a_size_is_columns_and_rows_within_what_a_console_takes() {
        let told = |cols, rows| {
            let size = size(cols, rows);
            (size.X, size.Y)
        };
        assert_eq!(told(100, 30), (100, 30));
        assert_eq!(told(0, 40_000), (1, 32_767));
        assert_eq!(told(40_000, 0), (32_767, 1));
    }

    #[test]
    fn a_program_sees_the_new_size_and_a_closed_console_takes_none() {
        let dir = tempfile::tempdir().expect("dir");
        let said = dir.path().join("said");
        let lane = Lane::open("cmd", &["/d", "/k"], &[]);
        // Its prompt is up: the shell is past its start.
        lane.shows(">");
        lane.console.resize(100, 30).expect("resize");
        let mut writer = lane.console.writer().expect("writer");
        // To a file: on the screen the console may write the blanks as movements of the cursor.
        let ask = format!("mode con >\"{}\"\r", said.display());
        let deadline = Instant::now() + PLENTY;
        loop {
            writer.write_all(ask.as_bytes()).expect("typed");
            thread::sleep(Duration::from_millis(200));
            let told = std::fs::read_to_string(&said).unwrap_or_default();
            let columns = told.lines().find(|line| line.contains("Columns"));
            if columns.and_then(|line| line.split_whitespace().last()) == Some("100") {
                break;
            }
            assert!(Instant::now() < deadline, "{told:?} {:?}", lane.shown());
        }
        lane.console.close();
        lane.console.resize(80, 24).expect("nothing to do");
    }

    #[test]
    fn a_batch_file_is_refused_and_told_why() {
        let dir = tempfile::tempdir().expect("dir");
        for file in ["tool.cmd", "tool.bat"] {
            std::fs::write(dir.path().join(file), "@echo off").expect("written");
        }
        let whole = dir.path().join("tool.cmd");
        let path = Some(dir.path().as_os_str().to_owned());
        for program in [
            "tool.cmd",
            "TOOL.BAT",
            whole.to_str().expect("a path in UTF-8"),
            // Windows drops these from the end of a name.
            "tool.cmd.",
            "tool.bat . ",
        ] {
            let error = find(program, dir.path(), path.clone()).expect_err(program);
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{program}");
            assert!(error.to_string().contains("through cmd"), "{error}");
        }
    }

    #[test]
    fn a_batch_file_written_in_a_roundabout_way_is_refused_too() {
        let dir = tempfile::tempdir().expect("dir");
        let whole = dir.path().join("tool.cmd");
        std::fs::write(&whole, "@echo off").expect("written");
        let whole = whole.to_str().expect("a path in UTF-8");
        for written in [r"\.", r"\sub\..", "::$DATA", ":stream"] {
            for program in [format!("{whole}{written}"), format!("tool.cmd{written}")] {
                let error = find(&program, dir.path(), None).expect_err(&program);
                assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{program}");
            }
        }
        // A folder with such a name does not make one of what is in it.
        for program in [r"tool.cmd\tool.exe", r"C:\tool.bat\tool"] {
            assert!(!is_batch(program), "{program}");
        }
    }

    #[test]
    fn a_character_of_two_units_is_heard_whole_as_keys() {
        assert_eq!(heard(&as_keys("\u{1FAE1}")), "\u{1FAE1}");
    }

    /// What a greeting shows of `chunks`, and how often it was asked.
    fn greeted(chunks: &[&str]) -> (String, usize) {
        let mut greeting = Greeting::default();
        let (mut shown, mut asked) = (Vec::new(), 0);
        for chunk in chunks {
            let (bytes, question) = greeting.hear(chunk.as_bytes());
            shown.extend(bytes);
            asked += usize::from(question);
        }
        shown.extend(greeting.end());
        (String::from_utf8(shown).expect("UTF-8"), asked)
    }

    #[test]
    fn the_question_at_the_start_is_answered_and_not_shown() {
        let expected = ("\x1b[?9001h\x1b[2Jhello".to_owned(), 1);
        assert_eq!(
            greeted(&["\x1b[?9001h\x1b[6n\x1b[2Jhello"]),
            expected.clone()
        );
        // Cut anywhere in two.
        let whole = "\x1b[?9001h\x1b[6n\x1b[2Jhello";
        for at in 0..=whole.len() {
            let (one, two) = whole.split_at(at);
            assert_eq!(greeted(&[one, two]), expected, "cut at {at}");
        }
    }

    #[test]
    fn a_question_a_program_asks_later_is_left_alone() {
        for said in [
            "hello\x1b[6n",
            "\x1b]0;title\x07\x1b[6n",
            "\x1b[?1004h text \x1b[6n",
        ] {
            assert_eq!(greeted(&[said]), (said.to_owned(), 0));
        }
        assert_eq!(greeted(&["\x1b[6n", "\x1b[6n"]), ("\x1b[6n".to_owned(), 1));
        // What was held comes out when the output ends.
        assert_eq!(greeted(&["\x1b["]), ("\x1b[".to_owned(), 0));
    }
}
