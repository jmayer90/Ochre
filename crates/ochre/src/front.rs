//! `ochre`: the console front of Ochre, for terminals and agents.
//!
//! Ochre itself is `ochre-app`, built as a Windows program so its window
//! opens without a console window beside it. A Windows program
//! started from a terminal cannot write to that terminal, and the terminal
//! does not wait for it, so this small console program runs `ochre-app`
//! from its own folder with the same arguments, waits for it, and returns
//! its exit code. Where its input or output is a terminal it copies it
//! through a pipe; pipes (an agent's `ochre mcp`) are handed over as they
//! are, so nothing is copied on the MCP path.

use std::io::{self, IsTerminal, Read, Write};
use std::process::{Command, ExitCode, Stdio};
use std::thread::JoinHandle;

fn main() -> ExitCode {
    let app = match std::env::current_exe() {
        Ok(exe) => exe.with_file_name(if cfg!(windows) {
            "ochre-app.exe"
        } else {
            "ochre-app"
        }),
        Err(e) => {
            eprintln!("ochre: could not find where this program is: {e}");
            return ExitCode::FAILURE;
        }
    };
    let through = |terminal: bool| {
        if terminal {
            Stdio::piped()
        } else {
            Stdio::inherit()
        }
    };
    let mut child = match Command::new(&app)
        .args(std::env::args_os().skip(1))
        .stdin(through(io::stdin().is_terminal()))
        .stdout(through(io::stdout().is_terminal()))
        .stderr(through(io::stderr().is_terminal()))
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            eprintln!("ochre: could not start {}: {e}", app.display());
            return ExitCode::FAILURE;
        }
    };
    // Typing into the terminal: a thread passes it on. It may still be
    // waiting for a line when the app ends; leaving then ends it.
    if let Some(mut to) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = copy(&mut io::stdin(), &mut to);
        });
    }
    let out = child
        .stdout
        .take()
        .map(|mut from| std::thread::spawn(move || copy(&mut from, &mut io::stdout())));
    let err = child
        .stderr
        .take()
        .map(|mut from| std::thread::spawn(move || copy(&mut from, &mut io::stderr())));
    let status = child.wait();
    for thread in [out, err].into_iter().flatten() {
        let _: Result<io::Result<()>, _> = JoinHandle::join(thread);
    }
    match status {
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
            None => ExitCode::FAILURE,
        },
        Err(e) => {
            eprintln!("ochre: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Copies until the end, flushing each piece so output shows as it comes.
fn copy(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    let mut buffer = [0u8; 8192];
    loop {
        let n = from.read(&mut buffer)?;
        if n == 0 {
            return Ok(());
        }
        to.write_all(&buffer[..n])?;
        to.flush()?;
    }
}
