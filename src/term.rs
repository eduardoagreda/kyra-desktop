use crate::procs;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Lane {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    out: Arc<Mutex<Vec<u8>>>,
    child: Box<dyn Child + Send + Sync>,
    _master: Box<dyn MasterPty + Send>,
}

fn has(bytes: &[u8], what: &[u8]) -> bool {
    bytes.windows(what.len()).any(|w| w == what)
}
pub fn show(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).escape_debug().to_string()
}

impl Lane {
    /// `answers`: as a service with no window would, to where the cursor is.
    fn open(program: &str, args: &[&str], env: &[(&str, &str)], answers: bool) -> Lane {
        let size = PtySize { rows: 30, cols: 120, pixel_width: 0, pixel_height: 0 };
        let pair = native_pty_system().openpty(size).expect("openpty");
        let mut command = CommandBuilder::new(program);
        command.args(args);
        for (k, v) in env {
            command.env(k, v);
        }
        let child = pair.slave.spawn_command(command).expect("spawn");
        let mut reader = pair.master.try_clone_reader().expect("reader");
        let writer = Arc::new(Mutex::new(pair.master.take_writer().expect("writer")));
        let out = Arc::new(Mutex::new(Vec::new()));
        let (sink, back) = (Arc::clone(&out), Arc::clone(&writer));
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
                if answers && has(&buf[..n], b"\x1b[6n") {
                    let mut w = back.lock().unwrap();
                    let _ = w.write_all(b"\x1b[1;1R").and_then(|()| w.flush());
                }
                if answers && std::env::var_os("TRIAL_STATUS").is_some() && has(&buf[..n], b"\x1b]7501;?") {
                    let mut w = back.lock().unwrap();
                    let _ = w.write_all(&keys("\x1b]7501;?\x1b\\")).and_then(|()| w.flush());
                }
            }
        });
        Lane { writer, out, child, _master: pair.master }
    }
    fn text(&self) -> Vec<u8> {
        self.out.lock().unwrap().clone()
    }
    fn send(&self, bytes: &[u8]) {
        let mut w = self.writer.lock().unwrap();
        w.write_all(bytes).and_then(|()| w.flush()).expect("send");
    }
    fn wait_for(&self, what: &[u8], secs: u64) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) {
            if has(&self.text(), what) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}
impl Drop for Lane {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

/// Text as the keys of Windows' own input mode (`?9001`), which its console asks for: each unit goes down and up.
fn keys(text: &str) -> Vec<u8> {
    let key = |unit: u16| format!("\x1b[0;0;{unit};1;0;1_\x1b[0;0;{unit};0;0;1_");
    text.encode_utf16().map(key).collect::<String>().into_bytes()
}

/// Ways of handing a program the answer that it can tell its status.
pub fn answers() {
    let log = log_file("answers.log");
    let st = "\x1b]7501;?\x1b\\";
    for (name, bytes) in [
        ("as it is, BEL", b"\x1b]7501;?\x07".to_vec()),
        ("as keys, ST", keys(st)),
        ("as keys, BEL", keys("\x1b]7501;?\x07")),
        ("letters as keys", keys("áñ€🫡")),
    ] {
        let _ = std::fs::remove_file(&log);
        let lane = Lane::open(&me(), &["child", "hear"], &[("TRIAL_LOG", &log)], true);
        lane.wait_for(b"READY", 10);
        lane.send(&bytes);
        std::thread::sleep(Duration::from_millis(500));
        println!("RESULT answer {name}: got={}", show(&std::fs::read(&log).unwrap_or_default()));
    }
}

const BASH: &str = r"C:\Program Files\Git\bin\bash.exe";

pub fn bash() {
    let say = r#"printf '\e]9;9;%s\e\\' "$(pwd -W)""#;
    let lane = Lane::open(BASH, &["--login", "-i"], &[("PROMPT_COMMAND", say)], true);
    let first = lane.wait_for(b"\x1b]9;9;", 30);
    lane.send(b"cd /c/Windows/System32\r");
    let moved = lane.wait_for(b"\x1b]9;9;C:/Windows/System32", 10);
    lane.send("echo áñ€\r".as_bytes());
    std::thread::sleep(Duration::from_secs(1));
    lane.send(b"sleep 30\r");
    std::thread::sleep(Duration::from_secs(1));
    lane.send(b"\x03");
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(1000));
    lane.send(b"echo ba''ck\r");
    let back = lane.wait_for(b"back", 10);
    println!("RESULT bash: first={first} after cd={moved}, Ctrl+C gave the prompt back={back} after {} ms", start.elapsed().as_millis());
    println!("RAW bash: {}", show(&lane.text()));
}

fn me() -> String {
    std::env::current_exe().unwrap().display().to_string()
}
fn log_file(name: &str) -> String {
    std::env::temp_dir().join(name).display().to_string()
}

pub fn sequences() {
    let lane = Lane::open(&me(), &["child", "say"], &[], true);
    println!("RESULT say: ended={}", lane.wait_for(b"END", 10));
    std::thread::sleep(Duration::from_millis(500));
    let got = lane.text();
    for (name, seq) in [
        ("7501 ended by BEL", &b"\x1b]7501;state=working:app=trial"[..]),
        ("7501 ended by ST", b"\x1b]7501;state=blocked:app=trial:msg=dHJ1c3Q="),
        ("9;9 folder", b"\x1b]9;9;C:\\Windows\\Temp"),
        ("0 title", b"\x1b]0;a title"),
        ("8 hyperlink", b"https://example.com"),
    ] {
        println!("RESULT out {name}: {}", has(&got, seq));
    }
    println!("RAW say: {}", show(&got));

    let log = log_file("hear.log");
    let _ = std::fs::remove_file(&log);
    let lane = Lane::open(&me(), &["child", "hear"], &[("TRIAL_LOG", &log)], true);
    println!("RESULT hear: ready={}", lane.wait_for(b"READY", 10));
    println!("RESULT out 7501 query: {}", lane.wait_for(b"\x1b]7501;?", 3));
    let mut before = 0;
    for (name, bytes) in [
        ("7501 answer", &b"\x1b]7501;?\x1b\\"[..]),
        ("ctrl+c", b"\x03"),
        ("letters", "áñ€🫡".as_bytes()),
        ("arrow up", b"\x1b[A"),
        ("wheel sideways", b"\x1b[<67;3;2M"),
        ("shift+tab", b"\x1b[Z"),
        ("bracketed paste", b"\x1b[200~a\rb\x1b[201~"),
        ("end", b"!"),
    ] {
        lane.send(bytes);
        std::thread::sleep(Duration::from_millis(400));
        let all = std::fs::read(&log).unwrap_or_default();
        println!("RESULT in {name}: same={} got={}", &all[before..] == bytes, show(&all[before..]));
        before = all.len();
    }
    println!("RAW hear: {}", show(&lane.text()));
}

pub fn cursor() {
    for answers in [false, true] {
        let start = Instant::now();
        let lane = Lane::open(&me(), &["child", "say"], &[], answers);
        let came = lane.wait_for(b"END", 8);
        println!(
            "RESULT cursor answered={answers}: program printed={came} after {} ms, asked={}",
            start.elapsed().as_millis(),
            has(&lane.text(), b"\x1b[6n")
        );
    }
}

pub fn prompts() {
    // The person's own prompt is kept, and the folder is said before it.
    let ps = "$global:KyraPrompt = $function:prompt; function global:prompt { $e = [char]27; \
              \"$e]9;9;$($executionContext.SessionState.Path.CurrentLocation.ProviderPath)$e\\\" + (& $global:KyraPrompt) }";
    let ps = ["-NoLogo", "-NoExit", "-Command", ps];
    let cmd_prompt = [("PROMPT", "$e]9;9;$P$e\\$P$G")];
    for (shell, args, env) in [
        ("pwsh.exe", &ps[..], &[][..]),
        ("powershell.exe", &ps[..], &[][..]),
        ("cmd.exe", &[][..], &cmd_prompt[..]),
    ] {
        let lane = Lane::open(shell, args, env, true);
        let first = lane.wait_for(b"\x1b]9;9;", 20);
        lane.send(b"cd C:\\Windows\\System32\r");
        let moved = lane.wait_for(b"\x1b]9;9;C:\\Windows\\System32", 10);
        let own = has(&lane.text(), b"System32>");
        println!("RESULT prompt {shell}: first={first} after cd={moved} own prompt kept={own}");
        println!("RAW prompt {shell}: {}", show(&lane.text()));
    }
}

/// Starts an agent as a person does, by its name in PowerShell, and tells what the processes say of it.
pub fn agent(name: &str, in_bash: bool) {
    let lane = match in_bash {
        true => Lane::open(BASH, &["--login", "-i"], &[], true),
        false => Lane::open("pwsh.exe", &["-NoLogo", "-NoProfile"], &[], true),
    };
    let job = procs::Job::around(lane.child.process_id().expect("pid"));
    println!("shell ready={}", lane.wait_for(if in_bash { b"$" } else { b">" }, 30));
    lane.send(format!("{name}\r").as_bytes());
    std::thread::sleep(Duration::from_secs(12));
    let shell = lane.child.process_id().expect("pid");
    println!("RESULT agent {name}: processes below the shell, by Toolhelp and by the command line of each");
    for p in procs::below(shell) {
        println!("  PROC depth={} pid={} exe={} line={:?}", p.depth, p.pid, p.exe, p.line);
    }
    for p in job.members() {
        println!("  JOB parent={} pid={} exe={} line={:?}", p.depth, p.pid, p.exe, p.line);
    }
    let out = lane.text();
    println!("RESULT agent {name}: asks 7501={} tells its status={}", has(&out, b"\x1b]7501;?"), has(&out, b"\x1b]7501;state"));
    let tail = &out[out.len().saturating_sub(5000)..];
    println!("RAW agent {name}: {}", show(tail));
    let ended = procs::end_all(shell);
    println!("RESULT agent {name}: still in the job after ending the ones below: {:?}", job.members().iter().map(|p| &p.exe[..]).collect::<Vec<_>>());
    println!("RESULT agent {name}: ended {ended:?}, left below the shell: {}", procs::below(shell).len());
}
