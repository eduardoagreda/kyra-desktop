//! The app's client of the session service on Windows, against the real `kyra-sessiond.exe`, each test on a
//! `KYRA_HOME` of its own. Build the service first; `KYRA_SESSIOND_BIN` overrides its path.
#![cfg(windows)]

use kyra_desktop_lib::daemon::{AttachEvent, Attachments, DaemonClient};
use kyra_desktop_lib::shell::{self, Machine, ShellChoice, ShellCommand};
use kyra_os::channel::{Listener, Stream};
use kyra_os::{ending, private};
use kyra_protocol::{
    read_frame, write_frame, Message, Request, SessionInfo, SessionStatus, SpawnSpec,
    SERVICE_VERSION,
};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// A shell of Windows takes its time to start on a computer at work.
const PATIENCE: Duration = Duration::from_secs(30);
const HELPER_HOME: &str = "KYRA_TEST_HOME";
const CLIENT: &str = "helper_client_that_creates_a_lane";
const STAND_IN: &str = "helper_service_of_another_version";
const MUTE: &str = "helper_service_that_answers_nothing";

fn sessiond_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("KYRA_SESSIOND_BIN") {
        return bin.into();
    }
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/kyra-sessiond.exe");
    assert!(bin.exists(), "build it first: cargo build -p kyra-sessiond");
    bin
}

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}");
        sleep(Duration::from_millis(50));
    }
}

/// Ends the process `pid` at once, as a crash would, with what it started.
fn kill_process(pid: u32) {
    let done = Command::new("taskkill")
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if !done.is_ok_and(|status| status.success()) {
        eprintln!("taskkill did not end {pid}");
    }
}

/// A test's own `KYRA_HOME`: when the test ends, pass or fail, so do its lanes, its service and its helpers.
struct Home {
    path: PathBuf,
    helpers: Vec<Child>,
    _tmp: TempDir,
}

impl Home {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        Home {
            path: tmp.path().join("h"),
            helpers: Vec::new(),
            _tmp: tmp,
        }
    }

    fn client(&self) -> DaemonClient {
        DaemonClient::connect_or_spawn(&self.path, &sessiond_bin()).expect("connect or spawn")
    }

    fn socket(&self) -> PathBuf {
        self.path.join("sessiond.sock")
    }

    /// Runs this test program again as the helper `name`, on this home.
    fn helper(&mut self, name: &str) {
        let child = Command::new(std::env::current_exe().expect("exe"))
            .args(["--ignored", "--exact", name])
            .env(HELPER_HOME, &self.path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("helper");
        self.helpers.push(child);
    }

    /// One request straight on the pipe, and who answered it.
    fn raw(&self, request: &Request) -> Option<(Message, Option<u32>)> {
        let mut stream = Stream::connect(&self.socket()).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let pid = stream.peer_pid();
        write_frame(&mut stream, request).ok()?;
        Some((read_frame(&mut stream).ok()?, pid))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        for mut helper in self.helpers.drain(..) {
            // Fails only for one that ended already.
            let _ = helper.kill();
            let _ = helper.wait();
        }
        // Asked of the pipe itself, so that a service that gives no answer is ended too: the one that serves this
        // home, and no other.
        let serving = Stream::connect(&self.socket()).ok();
        let pid = serving.and_then(|stream| stream.peer_pid());
        if let Some((Message::Sessions(list), _)) = self.raw(&Request::List) {
            for info in list {
                self.raw(&Request::Kill { id: info.id });
            }
        }
        if let Some(pid) = pid.filter(|&pid| pid != std::process::id()) {
            kill_process(pid);
            let start = Instant::now();
            while ending::is_running(pid) && start.elapsed() < PATIENCE {
                sleep(Duration::from_millis(50));
            }
        }
    }
}

fn spec(command: &[&str]) -> SpawnSpec {
    SpawnSpec {
        command: command.iter().map(|s| s.to_string()).collect(),
        cwd: std::env::temp_dir(),
        env: BTreeMap::new(),
        cols: 120,
        rows: 30,
        title: None,
    }
}

fn cmd() -> SpawnSpec {
    spec(&["cmd", "/d", "/k"])
}

fn create(client: &DaemonClient, spec: SpawnSpec) -> String {
    match client.request(Request::Create(spec)).expect("create") {
        Message::Created(info) => info.id,
        other => panic!("expected Created, got {other:?}"),
    }
}

fn list(client: &DaemonClient) -> Vec<SessionInfo> {
    match client.request(Request::List).expect("list") {
        Message::Sessions(list) => list,
        other => panic!("expected Sessions, got {other:?}"),
    }
}

/// What a lane wrote, as one attach stream tells it: the replay, then the output.
struct Screen {
    events: Receiver<AttachEvent>,
    seen: Vec<u8>,
}

impl Screen {
    fn attach(client: &DaemonClient, attachments: &Attachments, id: &str) -> Self {
        let (tx, events) = mpsc::channel();
        attachments
            .attach(client, id.to_string(), move |event| tx.send(event).is_ok())
            .expect("attach");
        Screen {
            events,
            seen: Vec::new(),
        }
    }

    fn until_shows(&mut self, text: &str) {
        let start = Instant::now();
        while !String::from_utf8_lossy(&self.seen).contains(text) {
            let left = PATIENCE.saturating_sub(start.elapsed());
            let event = self.events.recv_timeout(left);
            match event {
                Ok(AttachEvent::Message(Message::Replay { data, .. }))
                | Ok(AttachEvent::Message(Message::Output { data, .. })) => {
                    self.seen.extend(data.0);
                }
                Ok(AttachEvent::Message(Message::ReplayEnd { .. })) => {}
                other => panic!(
                    "never showed {text:?} ({other:?}): {:?}",
                    String::from_utf8_lossy(&self.seen)
                ),
            }
        }
    }
}

#[test]
fn a_lane_is_created_and_shows_what_it_answers() {
    let home = Home::new();
    let client = home.client();
    assert!(client.spawned());
    assert_eq!(client.serving_pid(), client.spawned_pid());
    let id = create(&client, cmd());
    let attachments = Attachments::default();
    let mut screen = Screen::attach(&client, &attachments, &id);
    screen.until_shows(">");

    // What the shell works out, so that the text typed is not taken for its answer.
    attachments
        .write(&client, &id, b"set /a 6*7*1000+1\r".to_vec())
        .expect("input");

    screen.until_shows("42001");
}

/// Writes each line it reads into the file it is given, until one says `end`.
const READER: &str = r#"param([string]$Into)
Write-Host "ready"
$lines = New-Object System.Collections.Generic.List[string]
while (($line = [Console]::ReadLine()) -ne 'end') { $lines.Add($line) }
[IO.File]::WriteAllText($Into, ($lines -join "`n"), (New-Object Text.UTF8Encoding($false)))
Write-Host "written"
"#;

#[test]
fn input_arrives_whole_and_in_order_with_an_accent_and_a_paste() {
    let home = Home::new();
    let client = home.client();
    let work = tempfile::tempdir().expect("tempdir");
    let script = work.path().join("reader.ps1");
    std::fs::write(&script, READER).expect("script");
    let heard = work.path().join("heard.txt");
    let id = create(
        &client,
        spec(&[
            "powershell.exe",
            "-NoLogo",
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            script.to_str().expect("utf-8"),
            heard.to_str().expect("utf-8"),
        ]),
    );
    let attachments = Attachments::default();
    let mut screen = Screen::attach(&client, &attachments, &id);
    screen.until_shows("ready");
    let input = attachments
        .input_channel(&client, &id)
        .expect("channel")
        .expect("attached");

    let pasted: Vec<String> = (0..100).map(|n| format!("pasted line {n}")).collect();
    // A terminal sends the lines of a paste as if each was entered.
    let paste: String = pasted.iter().map(|line| format!("{line}\r")).collect();
    let chunks = ["caf", "é ", "ñandú\r", &paste, "end\r"];
    let sent: Vec<_> = chunks
        .iter()
        .map(|chunk| input.enqueue(chunk.as_bytes().to_vec()).expect("enqueue"))
        .collect();
    for pending in sent {
        pending.wait().expect("taken");
    }

    screen.until_shows("written");
    let mut expected = vec!["café ñandú".to_string()];
    expected.extend(pasted);
    assert_eq!(
        std::fs::read_to_string(heard).expect("heard"),
        expected.join("\n")
    );
}

#[test]
fn a_lane_attached_again_still_shows_what_it_wrote() {
    let home = Home::new();
    let client = home.client();
    let id = create(&client, spec(&["cmd", "/d", "/k", "echo kept-output"]));
    let attachments = Attachments::default();
    // Kept: a stream nobody reads is dropped with what it gets next.
    let mut first = Screen::attach(&client, &attachments, &id);
    first.until_shows("kept-output");

    assert!(attachments.detach(&id));

    Screen::attach(&client, &attachments, &id).until_shows("kept-output");
}

/// Re-run by `the_service_and_its_lane_outlive_the_client` as the client that gets killed.
#[test]
#[ignore = "helper process"]
fn helper_client_that_creates_a_lane() {
    // Run by hand with `--ignored`, there is no home to serve.
    let Some(home) = std::env::var_os(HELPER_HOME).map(PathBuf::from) else {
        return;
    };
    let client = DaemonClient::connect_or_spawn(&home, &sessiond_bin()).expect("spawn");
    create(&client, spec(&["cmd", "/d", "/k", "echo outlived"]));
    loop {
        sleep(Duration::from_secs(1));
    }
}

#[test]
fn the_service_and_its_lane_outlive_the_client() {
    let mut home = Home::new();
    home.helper(CLIENT);
    wait_for(
        "the other client's lane",
        || matches!(home.raw(&Request::List), Some((Message::Sessions(list), _)) if list.len() == 1),
    );
    let served = home.raw(&Request::List).expect("list").1;

    let mut helper = home.helpers.pop().expect("helper");
    helper.kill().expect("kill the client");
    helper.wait().expect("wait");

    let client = home.client();
    assert!(!client.spawned(), "the service of before is still there");
    assert_eq!(client.serving_pid(), served);
    let lanes = list(&client);
    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].status, SessionStatus::Running);
    let attachments = Attachments::default();
    Screen::attach(&client, &attachments, &lanes[0].id).until_shows("outlived");
}

#[test]
fn kill_ends_the_lane() {
    let home = Home::new();
    let client = home.client();
    let id = create(&client, cmd());
    let attachments = Attachments::default();
    Screen::attach(&client, &attachments, &id).until_shows(">");

    attachments.kill(&client, id.clone()).expect("kill");

    assert!(!attachments.contains(&id));
    wait_for("the lane to end", || {
        matches!(list(&client)[0].status, SessionStatus::Exited { .. })
    });
}

fn counting(client: DaemonClient) -> (DaemonClient, Arc<AtomicUsize>) {
    let reported = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&reported);
    let client = client.with_on_respawn(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    (client, reported)
}

#[test]
fn a_service_that_died_is_replaced_by_the_next_request() {
    let home = Home::new();
    let (client, reported) = counting(home.client());
    let first = client.spawned_pid().expect("first");
    kill_process(first);
    wait_for("the service to die", || !ending::is_running(first));

    assert_eq!(list(&client), vec![]);

    assert_ne!(client.spawned_pid(), Some(first));
    assert_eq!(client.serving_pid(), client.spawned_pid());
    assert_eq!(reported.load(Ordering::SeqCst), 1);
}

#[test]
fn restart_asks_the_service_to_end_and_starts_another() {
    let home = Home::new();
    let (client, reported) = counting(home.client());
    let first = client.spawned_pid().expect("first");
    create(&client, cmd());

    client.restart().expect("restart");

    assert!(!ending::is_running(first));
    assert_ne!(client.spawned_pid(), Some(first));
    assert_eq!(client.serving_pid(), client.spawned_pid());
    assert_eq!(reported.load(Ordering::SeqCst), 1);
    assert_eq!(list(&client), vec![], "the terminals went with the old one");
    let previous = std::fs::read_to_string(home.path.join("sessions.prev.json"))
        .expect("the old service's list is kept");
    assert!(previous.contains("cmd"), "{previous}");
}

/// A service of the version before, which ends when it is asked to.
#[test]
#[ignore = "helper process"]
fn helper_service_of_another_version() {
    let Some(home) = std::env::var_os(HELPER_HOME).map(PathBuf::from) else {
        return;
    };
    ending::on_request(|| {}).expect("listen for the request to end");
    private::create_folder(&home).expect("home");
    let listener = Listener::bind(&home.join("sessiond.sock")).expect("bind");
    loop {
        let mut stream = listener.accept().expect("accept");
        let reply = match read_frame::<_, Request>(&mut stream) {
            Ok(Request::Version) => Message::Version {
                service: SERVICE_VERSION - 1,
            },
            Ok(_) => Message::Sessions(vec![]),
            Err(_) => continue,
        };
        // A client that left hears nothing.
        let _ = write_frame(&mut stream, &reply);
    }
}

#[test]
fn a_service_of_another_version_is_restarted_as_this_one() {
    let mut home = Home::new();
    home.helper(STAND_IN);
    wait_for("the stand-in to listen", || {
        home.raw(&Request::List).is_some()
    });
    let (client, reported) = counting(home.client());
    assert!(!client.spawned());
    assert_eq!(
        client.service_version().expect("version"),
        SERVICE_VERSION - 1
    );
    let old = client.serving_pid().expect("its pid");

    client.restart().expect("restart");

    assert!(!ending::is_running(old));
    assert_eq!(client.service_version().expect("version"), SERVICE_VERSION);
    assert_eq!(client.serving_pid(), client.spawned_pid());
    assert_eq!(reported.load(Ordering::SeqCst), 1);
}

/// A service that takes each connection and never answers.
#[test]
#[ignore = "helper process"]
fn helper_service_that_answers_nothing() {
    let Some(home) = std::env::var_os(HELPER_HOME).map(PathBuf::from) else {
        return;
    };
    private::create_folder(&home).expect("home");
    let listener = Listener::bind(&home.join("sessiond.sock")).expect("bind");
    let mut taken = Vec::new();
    loop {
        taken.push(listener.accept().expect("accept"));
    }
}

#[test]
fn the_end_of_a_test_ends_its_service_that_gives_no_answer_and_no_other() {
    let other = Home::new();
    let others = other.client().spawned_pid().expect("a service");
    let mut home = Home::new();
    home.helper(MUTE);
    wait_for("the mute service to listen", || {
        Stream::connect(&home.socket()).is_ok()
    });
    // Kept apart, so that the end of the home finds it by its pipe alone, as it would a real one.
    let mut mute = home.helpers.pop().expect("helper");

    drop(home);

    let gone = !ending::is_running(mute.id());
    // Fails only for one that ended already.
    let _ = mute.kill();
    let _ = mute.wait();
    assert!(gone, "the mute service was left running");
    assert!(ending::is_running(others), "another home's was ended");
}

/// This computer, but for what `var` says of a variable.
fn command_here(
    choice: ShellChoice,
    var: &dyn Fn(&str) -> Option<OsString>,
    start_file: &dyn Fn() -> Option<String>,
) -> ShellCommand {
    let machine = Machine {
        git_installs: kyra_os::registry::texts(r"SOFTWARE\GitForWindows", "InstallPath"),
        var,
        exists: &|path| path.symlink_metadata().is_ok_and(|found| !found.is_dir()),
        start_file,
    };
    shell::command_on(&machine, choice)
}

/// A test's own home for a person's shell and for Kyra's file, with a space and an accent: nothing is read from, or
/// written in, those of who runs the test.
struct ShellHome {
    dir: TempDir,
}

impl ShellHome {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = ShellHome { dir };
        std::fs::create_dir(home.person()).expect("home");
        home
    }

    fn person(&self) -> PathBuf {
        self.dir.path().join("home of José")
    }

    /// Git Bash as Kyra starts it, its file written here, for a lane of this person's.
    fn git_bash(&self) -> ShellCommand {
        let start_file = || {
            let path = shell::start_file::write(&self.dir.path().join("Kyra de José"));
            path.expect("start file")
                .into_os_string()
                .into_string()
                .ok()
        };
        let var = |name: &str| std::env::var_os(name);
        let mut command = command_here(ShellChoice::GitBash, &var, &start_file);
        let person = self.person().to_str().expect("utf-8").to_string();
        let history = format!(r"{person}\.bash_history");
        command.env.insert("HISTFILE".into(), history);
        command.env.insert("HOME".into(), person);
        command
    }
}

/// A lane of `command`, in a folder that has `José Pérez` and `it's José` in it.
struct ShellLane {
    client: DaemonClient,
    attachments: Attachments,
    screen: Screen,
    id: String,
    work: TempDir,
    _home: Home,
}

impl ShellLane {
    fn open(command: ShellCommand) -> Self {
        let home = Home::new();
        let client = home.client();
        let work = tempfile::tempdir().expect("tempdir");
        for name in ["José Pérez", "it's José"] {
            std::fs::create_dir(work.path().join(name)).expect("folder");
        }
        let mut spec = spec(&[]);
        spec.cwd = work.path().to_path_buf();
        spec.env.insert("TERM".into(), "xterm-256color".into());
        command.start(&mut spec);
        let id = create(&client, spec);
        let attachments = Attachments::default();
        let screen = Screen::attach(&client, &attachments, &id);
        ShellLane {
            client,
            attachments,
            screen,
            id,
            work,
            _home: home,
        }
    }

    /// Types `line` and waits until the lane shows `text`.
    fn says(&mut self, line: &str, text: &str) {
        self.enter(line);
        self.screen.until_shows(text);
    }

    fn enter(&mut self, line: &str) {
        let typed = format!("{line}\r").into_bytes();
        self.attachments
            .write(&self.client, &self.id, typed)
            .expect("input");
    }

    /// Goes to each folder by `cd` and waits for the lane to be said to be there, with no program in front.
    fn tells_where_it_goes(&mut self) {
        for (line, name) in [
            ("cd 'José Pérez'", "José Pérez"),
            (r#"cd "../it's José""#, "it's José"),
        ] {
            self.enter(line);
            let there = std::fs::canonicalize(self.work.path().join(name)).expect("folder");
            let start = Instant::now();
            loop {
                let info = list(&self.client).remove(0);
                let said = info.live_cwd.as_ref();
                let said = said.and_then(|folder| std::fs::canonicalize(folder).ok());
                if said.as_ref() == Some(&there) && info.foreground.is_none() {
                    break;
                }
                assert!(start.elapsed() < PATIENCE, "not in {name}: {info:?}");
                sleep(Duration::from_millis(50));
            }
        }
    }
}

#[test]
fn a_lane_of_git_bash_runs_says_its_folder_and_keeps_the_persons_prompt_command() {
    let found = shell::git_bash().expect("Git Bash");
    assert!(found.ends_with(r"bin\bash.exe"), "{found:?}");
    let home = ShellHome::new();
    let mut command = home.git_bash();
    let theirs = r#"printf 'MINE:%s;\n' "$?""#;
    command.env.insert("PROMPT_COMMAND".into(), theirs.into());
    let mut lane = ShellLane::open(command);
    lane.screen.until_shows("MINE:0;");

    lane.says("echo $((6*7))000", "42000");
    lane.says("(exit 7)", "MINE:7;");
    lane.says("echo S=$?", "S=7");

    lane.tells_where_it_goes();
}

#[test]
fn a_lane_of_git_bash_says_its_folder_after_a_bashrc_assigns_the_prompt_command() {
    let home = ShellHome::new();
    // Git for Windows makes the `.bash_profile` that reads it.
    std::fs::write(
        home.person().join(".bashrc"),
        "PROMPT_COMMAND='printf \"MINE:%s;\\n\" \"$?\"'\nalias kyra-ll='echo ali$((1+1))'\n",
    )
    .expect("bashrc");
    let mut lane = ShellLane::open(home.git_bash());
    lane.screen.until_shows("MINE:0;");

    lane.says("kyra-ll", "ali2");
    lane.says("(exit 7)", "MINE:7;");

    lane.tells_where_it_goes();
}

#[test]
fn a_lane_of_each_powershell_runs_says_its_folder_and_keeps_the_persons_prompt() {
    let seventh = shell::command(ShellChoice::PowerShell);
    assert!(seventh.program.ends_with(r"\pwsh.exe"), "{seventh:?}");
    let without = |name: &str| match name {
        "PATH" | "ProgramFiles" => None,
        _ => std::env::var_os(name),
    };
    let of_windows = command_here(ShellChoice::PowerShell, &without, &|| None);
    assert_eq!(of_windows.program, "powershell.exe");
    for mut command in [seventh, of_windows] {
        // As a profile would have it, before Kyra's prompt goes around it.
        let script = command.args.last_mut().expect("script");
        *script = format!(
            "function global:prompt {{ 'MINE:' + $global:? + ':' + $LASTEXITCODE + ';> ' }}; {script}"
        );
        let mut lane = ShellLane::open(command);
        lane.screen.until_shows("MINE:True:;");

        lane.says("6*7*1000+1", "42001");
        lane.says("cmd /c exit 7", "MINE:False:7;");
        lane.says("'S=' + $? + ';L=' + $LASTEXITCODE", "S=False;L=7");

        lane.tells_where_it_goes();
    }
}

#[test]
fn a_persons_prompt_that_says_nothing_shows_one_in_powershell() {
    let mut command = shell::command(ShellChoice::PowerShell);
    let script = command.args.last_mut().expect("script");
    *script = format!("function global:prompt {{ '' }}; {script}");
    let mut lane = ShellLane::open(command);
    lane.screen.until_shows("PS> ");
}
