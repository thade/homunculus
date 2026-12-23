//! Acting on a menu outcome without a shell hook: run as a subprocess, or
//! put the command on the clipboard. The hook (docs/design.md § Shell
//! integration) replaces this with a line of JSON on fd 3.

use std::io::{self, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, ExitStatus, Stdio};

/// Ignores Ctrl-C and Ctrl-\ in this process until dropped, as system(3)
/// does. The terminal sends them to the command too, and it decides what they
/// mean: were hm to die first, the shell would take the terminal back from a
/// pager or REPL that is still using it.
struct IgnoreInterrupts {
    int: libc::sighandler_t,
    quit: libc::sighandler_t,
}

impl IgnoreInterrupts {
    fn new() -> Self {
        // SAFETY: SIG_IGN installs no handler, so no code of ours runs in one.
        unsafe {
            Self {
                int: libc::signal(libc::SIGINT, libc::SIG_IGN),
                quit: libc::signal(libc::SIGQUIT, libc::SIG_IGN),
            }
        }
    }

    /// Runs `cmd` with the signals as they were before: an ignored signal
    /// would stay ignored in the command, and Ctrl-C could not stop it.
    fn status(&self, cmd: &mut Command) -> io::Result<ExitStatus> {
        let (int, quit) = (self.int, self.quit);
        // SAFETY: signal(2) is async-signal-safe, so it may run after fork.
        unsafe {
            cmd.pre_exec(move || {
                libc::signal(libc::SIGINT, int);
                libc::signal(libc::SIGQUIT, quit);
                Ok(())
            });
        }
        cmd.status()
    }
}

impl Drop for IgnoreInterrupts {
    fn drop(&mut self) {
        // SAFETY: puts back what `new` found.
        unsafe {
            libc::signal(libc::SIGINT, self.int);
            libc::signal(libc::SIGQUIT, self.quit);
        }
    }
}

/// Run under `bash -c` (the model writes bash syntax; `sh` is dash on Debian
/// and rejects it), falling back to `sh` where bash is absent. Terminal is
/// inherited. Returns the exit code; a signal death maps to 128 + signal, as
/// shells do. Ctrl-C while it runs is the command's to handle.
pub fn run(cmd: &str) -> io::Result<i32> {
    let signals = IgnoreInterrupts::new();
    let status = match signals.status(Command::new("bash").arg("-c").arg(cmd)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            signals.status(Command::new("sh").arg("-c").arg(cmd))?
        }
        other => other?,
    };
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)))
}

/// First clipboard tool found on `$PATH`. Returns its name.
pub fn copy(text: &str) -> io::Result<&'static str> {
    const TOOLS: &[(&str, &[&str])] = &[
        ("pbcopy", &[]),
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    for (tool, args) in TOOLS {
        let Ok(mut child) = Command::new(tool)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        // A write error (EPIPE when the tool exits early) counts as that tool
        // failing, like a non-zero exit: move on to the next one.
        let written = child
            .stdin
            .take()
            .is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
        if child.wait()?.success() && written {
            return Ok(tool);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "no clipboard tool found (pbcopy, wl-copy, xclip, xsel)",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_returns_exit_code() {
        assert_eq!(run("exit 3").unwrap(), 3);
        assert_eq!(run("true").unwrap(), 0);
        // bash syntax, which dash would reject
        assert_eq!(run("[[ 1 == 1 ]] && diff <(echo a) <(echo a)").unwrap(), 0);
    }

    #[test]
    fn run_maps_signals_like_a_shell() {
        assert_eq!(run("kill -TERM $$").unwrap(), 143);
    }
}
