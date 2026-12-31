//! Programs that run inside the terminal and write what they got to the file in TRIAL_LOG.
use std::io::{Read, Write};
use windows_sys::Win32::System::Console::*;

pub fn main(what: &str) {
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        GetConsoleMode(out, &mut mode);
        SetConsoleMode(out, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING | ENABLE_PROCESSED_OUTPUT);
        SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), ENABLE_VIRTUAL_TERMINAL_INPUT);
        SetConsoleOutputCP(65001);
        SetConsoleCP(65001);
    }
    let mut out = std::io::stdout();
    match what {
        "say" => {
            for part in [
                "BEGIN ",
                "\x1b]7501;state=working:app=trial\x07",
                "middle ",
                "\x1b]7501;state=blocked:app=trial:msg=dHJ1c3Q=\x1b\\",
                "\x1b]9;9;C:\\Windows\\Temp\x1b\\",
                "\x1b]0;a title\x07",
                "\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\",
                " END\r\n",
            ] {
                out.write_all(part.as_bytes()).unwrap();
                out.flush().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        "hear" => {
            out.write_all(b"\x1b[?1000h\x1b[?1006hREADY\r\n\x1b]7501;?\x1b\\").unwrap();
            out.flush().unwrap();
            let log = std::env::var("TRIAL_LOG").unwrap();
            let (mut all, mut buf) = (Vec::new(), [0u8; 1024]);
            while let Ok(n) = std::io::stdin().read(&mut buf) {
                all.extend_from_slice(&buf[..n]);
                std::fs::write(&log, &all).unwrap();
                if n == 0 || all.contains(&b'!') {
                    break;
                }
            }
        }
        _ => panic!("{what}"),
    }
}
