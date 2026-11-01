//! The real terminal: `/dev/tty` for output and lines, crossterm for single
//! keys. Raw mode is entered only for the duration of one keypress and is
//! restored by a guard, so a panic or Ctrl-C never leaves the shell raw.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, read};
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

fn decode(ev: KeyEvent) -> Key {
    let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
    match ev.code {
        KeyCode::Char('c') | KeyCode::Char('d') if ctrl => Key::CtrlC,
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
