//! Acting on a menu outcome without a shell hook: run as a subprocess, or
//! put the command on the clipboard. The hook (docs/design.md § Shell
//! integration) replaces this with a line of JSON on fd 3.

use std::io::{self, Write};
use std::process::{Command, Stdio};

/// Run under `bash -c` (the model writes bash syntax; `sh` is dash on Debian
/// and rejects it), falling back to `sh` where bash is absent. Terminal is
/// inherited. Returns the exit code; a signal death maps to 128 + signal, as
/// shells do.
pub fn run(cmd: &str) -> io::Result<i32> {
    let status = match Command::new("bash").arg("-c").arg(cmd).status() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Command::new("sh").arg("-c").arg(cmd).status()?
        }
        other => other?,
    };
    Ok(status.code().unwrap_or_else(|| {
        use std::os::unix::process::ExitStatusExt;
        128 + status.signal().unwrap_or(0)
    }))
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
