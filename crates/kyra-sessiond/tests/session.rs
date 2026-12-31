use kyra_protocol::{AgentNeed, AgentState, SessionStatus, SpawnSpec};
use kyra_sessiond::sessions::Session;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

const DEADLINE: Duration = Duration::from_secs(5);

fn spec(command: &[&str], cwd: &std::path::Path) -> SpawnSpec {
    SpawnSpec {
        command: command.iter().map(|s| s.to_string()).collect(),
        cwd: cwd.to_path_buf(),
        env: BTreeMap::new(),
        cols: 80,
        rows: 24,
        title: None,
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
        sleep(Duration::from_millis(10));
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

struct Spawned {
    session: Session,
    output: Arc<Mutex<Vec<u8>>>,
    exit: Arc<Mutex<Option<Option<i32>>>>,
}

fn spawn(id: &str, command: &[&str]) -> (Spawned, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let output = Arc::new(Mutex::new(Vec::new()));
    let exit = Arc::new(Mutex::new(None));
    let (out, ex) = (Arc::clone(&output), Arc::clone(&exit));
    let session = Session::spawn(
        id.to_string(),
        spec(command, dir.path()),
        Box::new(move |data| out.lock().unwrap().extend_from_slice(data)),
        Box::new(move |code| *ex.lock().unwrap() = Some(code)),
    )
    .expect("spawn");
    (
        Spawned {
            session,
            output,
            exit,
        },
        dir,
    )
}

impl Spawned {
    fn wait_for_output(&self, needle: &[u8]) {
        wait_until(&format!("{needle:?}"), || {
            contains(&self.output.lock().unwrap(), needle)
        });
    }
}

#[cfg(unix)]
#[test]
fn input_bytes_reach_the_child_and_come_back_unchanged() {
    // Raw mode: the tty must not translate bytes, so only Kyra's own path is measured.
    let (s, _dir) = spawn(
        "s-input",
        &["sh", "-c", "stty raw -echo; printf READY; cat"],
    );
    s.wait_for_output(b"READY");
    let sent: &[u8] = b"hola \xe2\x82\xac\r\n\xff\x00end\n";
    s.session.write_input(sent).expect("write");
    wait_until("the echo", || contains(&s.output.lock().unwrap(), sent));
    assert!(contains(&s.session.scrollback(), sent));
    s.session.kill().expect("kill");
}

#[test]
fn the_child_sees_its_kyra_session_id() {
    let (s, _dir) = spawn("s-env-123", &["sh", "-c", "printf %s \"$KYRA_SESSION_ID\""]);
    s.wait_for_output(b"s-env-123");
}

#[test]
fn an_exit_is_reported_with_its_code() {
    let (s, _dir) = spawn("s-exit", &["sh", "-c", "exit 7"]);
    wait_until("on_exit", || s.exit.lock().unwrap().is_some());
    assert_eq!(*s.exit.lock().unwrap(), Some(Some(7)));
    assert_eq!(
        s.session.info().status,
        SessionStatus::Exited { code: Some(7) }
    );
}

#[test]
fn created_at_is_rfc3339_utc() {
    let (s, _dir) = spawn("s-time", &["sh", "-c", "exit 0"]);
    let created = s.session.info().created_at;
    let parsed =
        time::OffsetDateTime::parse(&created, &time::format_description::well_known::Rfc3339)
            .expect("rfc3339");
    assert!(created.ends_with('Z') && parsed.offset().is_utc());
}

#[test]
fn kill_terminates_a_child_that_ignores_hup() {
    let (s, _dir) = spawn(
        "s-kill",
        &["sh", "-c", "trap '' HUP; printf READY; exec sleep 100"],
    );
    s.wait_for_output(b"READY");
    s.session.kill().expect("kill");
    wait_until("on_exit", || s.exit.lock().unwrap().is_some());
    assert!(matches!(
        s.session.info().status,
        SessionStatus::Exited { .. }
    ));
}

#[test]
fn kill_after_exit_is_an_error() {
    let (s, _dir) = spawn("s-late-kill", &["sh", "-c", "exit 0"]);
    wait_until("on_exit", || s.exit.lock().unwrap().is_some());
    let error = s.session.kill().expect_err("kill after exit");
    assert!(format!("{error:#}").contains("already exited"));
}

fn drain_until_exited(
    rx: &std::sync::mpsc::Receiver<kyra_protocol::Message>,
) -> (Vec<u8>, Option<i32>) {
    let mut seen = Vec::new();
    loop {
        match rx
            .recv_timeout(DEADLINE)
            .expect("message before the deadline")
        {
            kyra_protocol::Message::Output { data, .. } => seen.extend_from_slice(&data.0),
            kyra_protocol::Message::Exited { code, .. } => return (seen, code),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn a_stuck_reader_cannot_delay_exited_beyond_the_drain_bound() {
    let dir = tempfile::tempdir().expect("tempdir");
    // The first chunk parks the reader for 3 s; Exited must not wait for it past DRAIN_TIMEOUT (1 s).
    let session = Session::spawn(
        "stuck".into(),
        spec(&["sh", "-c", "printf x; exit 5"], dir.path()),
        Box::new(|_| sleep(Duration::from_secs(3))),
        Box::new(|_| {}),
    )
    .expect("spawn");
    let start = Instant::now();
    let rx = session.attach().live;
    let (_, code) = drain_until_exited(&rx);
    assert_eq!(code, Some(5));
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "waited {:?}",
        start.elapsed()
    );
}

#[test]
fn attaching_after_exit_yields_the_scrollback_then_exited() {
    let (s, _dir) = spawn("late", &["sh", "-c", "printf done; exit 6"]);
    wait_until("exit", || s.exit.lock().unwrap().is_some());
    let attachment = s.session.attach();
    let (replay, rx) = (attachment.replay, attachment.live);
    assert!(contains(&replay, b"done"));
    let (seen, code) = drain_until_exited(&rx);
    assert!(seen.is_empty());
    assert_eq!(code, Some(6));
}

#[cfg(unix)]
#[test]
fn an_explicit_spec_env_overrides_kyras_term_program() {
    let dir = tempfile::tempdir().expect("tempdir");
    let output = Arc::new(Mutex::new(Vec::new()));
    let out = Arc::clone(&output);
    let mut spec = spec(&["sh", "-c", "printf '<%s>' \"$TERM_PROGRAM\""], dir.path());
    spec.env.insert("TERM_PROGRAM".into(), "Custom".into());
    let _session = Session::spawn(
        "s-term-program".into(),
        spec,
        Box::new(move |data| out.lock().unwrap().extend_from_slice(data)),
        Box::new(|_| {}),
    )
    .expect("spawn");
    wait_until("the program name", || {
        contains(&output.lock().unwrap(), b">")
    });
    assert_eq!(String::from_utf8_lossy(&output.lock().unwrap()), "<Custom>");
}

#[cfg(unix)]
#[test]
fn a_program_that_asks_is_answered_and_its_status_is_told_until_it_ends() {
    // Monitor mode gives the program its own foreground group, as a login shell does.
    let program = r#"stty raw -echo; printf '\033]7501;?\033\\'; head -c 10 | od -An -c;
        printf '\033]7501;state=blocked:kind=permission\007'; head -c 1 >/dev/null"#;
    let script = format!(
        "set -m; sh -c '{}'; echo back; sleep 30",
        program.replace('\'', r"'\''")
    );
    let (spawned, _dir) = spawn("asks", &["/bin/sh", "-c", &script]);
    let status = || spawned.session.located_info().agent;
    wait_until("the status", || status().is_some());
    let told = status().expect("status");
    assert_eq!(
        (told.state, told.need, told.seen),
        (AgentState::Blocked, Some(AgentNeed::Permission), false)
    );
    spawned.wait_for_output(b"7   5   0   1   ;   ?");
    spawned.session.see(told.change);
    assert!(status().expect("status").seen);
    assert_eq!(spawned.session.info().agent, None, "never saved to disk");
    spawned.session.write_input(b"x").expect("input");
    spawned.wait_for_output(b"back");
    assert_eq!(status(), None, "the program ended without clearing it");
    spawned.session.kill().expect("kill");
}

#[cfg(unix)]
#[test]
fn a_lane_whose_own_process_is_a_program_names_it_and_one_that_is_a_shell_does_not() {
    // As `open -- /bin/zsh -lc 'exec claude ...'` leaves it: the program took the shell's place.
    let (program, _dir) = spawn("program", &["/bin/sh", "-c", "exec sleep 30"]);
    let front = || program.session.located_info().foreground;
    wait_until("the program", || front().as_deref() == Some("sleep"));
    let (shell, _dir) = spawn("shell", &["/bin/sh", "-c", "echo up; read line"]);
    shell.wait_for_output(b"up");
    assert_eq!(shell.session.located_info().foreground, None);
    program.session.kill().expect("kill");
    shell.session.kill().expect("kill");
}

#[cfg(unix)]
#[test]
fn a_lane_opened_for_a_script_names_the_script_and_not_the_shell_that_reads_it() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().expect("tempdir");
    let script = folder.path().join("deploy.sh");
    std::fs::write(&script, "#!/bin/sh\necho up\nread line\n").expect("script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let (lane, _dir) = spawn("script", &[script.to_str().expect("a path")]);
    lane.wait_for_output(b"up");
    let front = lane.session.located_info().foreground;
    lane.session.kill().expect("kill");
    assert_eq!(front.as_deref(), Some("deploy.sh"));
}

#[cfg(windows)]
#[test]
fn a_program_that_asks_is_answered_in_keys_and_its_status_is_told() {
    // A program below the shell, as an agent is. Without quotes or pipes, which `cmd` would read its own way.
    let program = "$e=[char]27; [Console]::Write($e+']7501;?'+$e+'\\'); $h=@(); \
        foreach($i in 1..10){$h+=[int][Console]::ReadKey($true).KeyChar}; [Console]::Write('HEARD:'+($h -join ',')+';'); \
        [Console]::Write($e+']7501;state=blocked:kind=permission'+[char]7); Start-Sleep 30";
    let command = [
        "cmd",
        "/d",
        "/c",
        "powershell",
        "-NoProfile",
        "-Command",
        program,
    ];
    let (spawned, _dir) = spawn("asks", &command);
    let patient = |what: &str, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}: {:?}",
                String::from_utf8_lossy(&spawned.output.lock().unwrap())
            );
            sleep(Duration::from_millis(100));
        }
    };
    let heard = b"HEARD:27,93,55,53,48,49,59,63,27,92;";
    patient("the answer, whole", &|| {
        contains(&spawned.output.lock().unwrap(), heard)
    });
    let status = || spawned.session.located_info().agent;
    patient("the status", &|| status().is_some());
    let told = status().expect("status");
    assert_eq!(
        (told.state, told.need),
        (AgentState::Blocked, Some(AgentNeed::Permission))
    );
    spawned.session.kill().expect("kill");
}
