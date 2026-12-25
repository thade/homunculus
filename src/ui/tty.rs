//! The real terminal: `/dev/tty` for output and lines, crossterm for single
//! keys. Raw mode is entered only for the duration of one keypress and is
//! restored by a guard, so a panic or Ctrl-C never leaves the shell raw.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, poll, read};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, size};

use super::menu::{Key, Terminal};

pub struct Tty {
    out: File,
    input: BufReader<File>,
    colour: bool,
}

impl Tty {
    /// `None` when there is no controlling terminal: print-only mode.
    pub fn open() -> Option<Self> {
        let out = File::options().write(true).open("/dev/tty").ok()?;
        let input = File::open("/dev/tty").ok()?;
        Some(Self {
            out,
            input: BufReader::new(input),
            colour: wants_colour(),
        })
    }
}

/// `NO_COLOR` set to anything non-empty turns colour off (no-color.org), and
/// so does a dumb terminal. Everything else gets it: /dev/tty is a terminal
/// by definition, so there is no pipe to check for.
fn wants_colour() -> bool {
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let dumb = std::env::var("TERM").is_ok_and(|t| t == "dumb");
    !no_color && !dumb
}

struct RawGuard;

impl RawGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        Ok(Self)
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
    }
}

/// How long `discard_input` waits for one more key before calling the input
/// empty. Not zero: crossterm's `poll` returns without reading at zero.
const DRAIN: Duration = Duration::from_millis(10);

/// A key held with anything but Shift is a different key: Ctrl-Y must not
/// count as the `y` that runs a command.
fn decode(ev: KeyEvent) -> Key {
    let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
    match ev.code {
        KeyCode::Char('c') | KeyCode::Char('d') if ctrl => Key::CtrlC,
        // Enter pressed just before raw mode came on: the terminal has made
        // a line feed of it, which is also what Ctrl-J sends.
        KeyCode::Char('j') if ev.modifiers == KeyModifiers::CONTROL => Key::Enter,
        _ if !(ev.modifiers - KeyModifiers::SHIFT).is_empty() => Key::Other,
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Tab => Key::Tab,
        KeyCode::Esc => Key::Esc,
        _ => Key::Other,
    }
}

impl Terminal for Tty {
    fn key(&mut self) -> io::Result<Key> {
        self.out.flush()?;
        let _raw = RawGuard::enter()?;
        loop {
            if let Event::Key(ev) = read()?
                && ev.kind == KeyEventKind::Press
            {
                return Ok(decode(ev));
            }
        }
    }

    /// Raw mode makes a half-typed line readable, and reading through
    /// crossterm empties its own queue as well as the kernel's.
    fn discard_input(&mut self) -> io::Result<()> {
        let _raw = RawGuard::enter()?;
        while poll(DRAIN)? {
            read()?;
        }
        Ok(())
    }

    /// Raw mode here too, for a half-typed line. Asks how much there is
    /// rather than reading, so the shell still gets it.
    fn typed_ahead(&mut self) -> io::Result<bool> {
        let _raw = RawGuard::enter()?;
        let mut waiting: libc::c_int = 0;
        // SAFETY: FIONREAD writes one int, to the one it is given.
        let r = unsafe {
            libc::ioctl(
                self.input.get_ref().as_raw_fd(),
                libc::FIONREAD,
                &mut waiting,
            )
        };
        Ok(r == 0 && waiting > 0)
    }

    fn line(&mut self, prompt: &str) -> io::Result<Option<String>> {
        self.out.write_all(prompt.as_bytes())?;
        self.out.flush()?;
        let mut s = String::new();
        if self.input.read_line(&mut s)? == 0 {
            return Ok(None);
        }
        Ok(Some(s.trim_end_matches(['\n', '\r']).to_owned()))
    }

    fn write(&mut self, s: &str) -> io::Result<()> {
        self.out.write_all(s.as_bytes())
    }

    fn colour(&self) -> bool {
        self.colour
    }

    /// Asked at each draw, so a resize while the menu is open is honoured. A
    /// terminal that will not say gets the classic 80.
    fn width(&self) -> usize {
        match size() {
            Ok((c, _)) if c > 0 => usize::from(c),
            _ => 80,
        }
    }

    /// Likewise; a terminal that will not say gets the classic 24.
    fn height(&self) -> usize {
        match size() {
            Ok((_, r)) if r > 0 => usize::from(r),
            _ => 24,
        }
    }
}

/// Waits until the line editor of the shell is up, then asks the terminal
/// for its status. It answers with a key, which the bash hook has made stand
/// for a command. Any sooner and the answer would be echoed at the prompt.
pub fn nudge() -> io::Result<()> {
    const LONGEST: Duration = Duration::from_secs(10);
    let mut tty = File::options().read(true).write(true).open("/dev/tty")?;
    // SAFETY: SIG_IGN installs no handler. In the background, where this
    // runs, `stty tostop` would have writing stop it.
    unsafe { libc::signal(libc::SIGTTOU, libc::SIG_IGN) };
    let started = std::time::Instant::now();
    while started.elapsed() < LONGEST {
        // SAFETY: all zeroes is a value of this plain struct, and tcgetattr
        // writes to the one it is given.
        let (r, mode) = unsafe {
            let mut mode: libc::termios = std::mem::zeroed();
            (libc::tcgetattr(tty.as_raw_fd(), &mut mode), mode)
        };
        if r != 0 {
            return Err(io::Error::last_os_error());
        }
        // A line editor takes keys as they come, and not by the line.
        if mode.c_lflag & libc::ICANON == 0 {
            return tty.write_all(b"\x1b[5n");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shift_may_be_held_with_a_key() {
        let key = |code, mods| decode(KeyEvent::new(code, mods));
        let y = KeyCode::Char('y');
        assert_eq!(key(y, KeyModifiers::NONE), Key::Char('y'));
        assert_eq!(key(KeyCode::Char('Y'), KeyModifiers::SHIFT), Key::Char('Y'));
        for mods in [
            KeyModifiers::CONTROL,
            KeyModifiers::ALT,
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ] {
            assert_eq!(key(y, mods), Key::Other, "{mods:?}");
            assert_eq!(key(KeyCode::Enter, mods), Key::Other, "{mods:?}");
        }
        assert_eq!(
            key(KeyCode::Char('j'), KeyModifiers::CONTROL),
            Key::Enter,
            "a line feed"
        );
        for c in ['c', 'd'] {
            assert_eq!(key(KeyCode::Char(c), KeyModifiers::CONTROL), Key::CtrlC);
        }
    }
}
