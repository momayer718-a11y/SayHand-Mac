//! For terminals. They do not wait for a program with windows, so this does: it is delivered as sayhand.com beside sayhand.exe, and Windows
//! looks for .com first when somebody types `sayhand`.
#[cfg(windows)]
use std::process::{Command, exit};

#[cfg(not(windows))]
fn main() { eprintln!("macOS: run sayhand directly"); }
#[cfg(windows)]
fn main() {
    let rest: Vec<_> = std::env::args_os().skip(1).collect();
    let started = std::env::current_exe().and_then(|me| Command::new(me.with_file_name("sayhand.exe")).args(&rest).spawn());
    match started {
        // the interface goes on without the terminal
        Ok(_) if rest.is_empty() => {}
        Ok(mut c) => exit(c.wait().ok().and_then(|s| s.code()).unwrap_or(1)),
        Err(e) => {
            eprintln!("sayhand.exe：{e}");
            exit(1)
        }
    }
}
