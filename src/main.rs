//! `trial <question>` asks one; `trial child <what>` is the program inside the terminal.
#[cfg(windows)]
mod child;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod procs;
#[cfg(windows)]
mod term;

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["child", what] => child::main(what),
        ["term"] => term::sequences(),
        ["cursor"] => term::cursor(),
        ["prompt"] => term::prompts(),
        ["agent", name] => term::agent(name, false),
        ["agent", name, "bash"] => term::agent(name, true),
        ["answers"] => term::answers(),
        ["bash"] => term::bash(),
        ["pipe"] => pipe::main(),
        _ => panic!("unknown: {words:?}"),
    }
}
#[cfg(not(windows))]
fn main() {}
