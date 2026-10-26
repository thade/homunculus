//! Proposal in, decision out. No terminal code here.

use std::fmt::Write as _;
use std::io;

use crate::model::{Proposal, Tier};

/// One keypress, already decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enter,
    Tab,
    Esc,
    CtrlC,
    Char(char),
    Other,
}

/// What the menu needs from a terminal. Raw mode is the adapter's business:
/// `key` reads one keypress without echo, `line` reads a whole line with the
/// terminal's own editing.
pub trait Terminal {
    fn key(&mut self) -> io::Result<Key>;
    /// `None` on end of input.
    fn line(&mut self, prompt: &str) -> io::Result<Option<String>>;
    fn write(&mut self, s: &str) -> io::Result<()>;
}

/// The user's decision. `Run`, `Prompt` and `Copy` carry the command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Run(String),
    /// Hand to the shell prompt (Tab). Without a hook the caller copies it.
    Prompt(String),
    Copy(String),
    /// Ask the model again with this instruction.
    Refine(String),
    Quit,
}

/// How much the tier asks for before running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Enter,
    Y,
    TypedYes,
}

/// `None` means no parser has looked at the command: round up, as the design
/// says for anything unknown.
fn confirm_for(tier: Option<Tier>) -> Confirm {
    match tier {
        Some(Tier::Read | Tier::WriteLocal) => Confirm::Enter,
        Some(Tier::WriteWide) | None => Confirm::Y,
        Some(Tier::Privileged) => Confirm::TypedYes,
    }
}

fn badge(tier: Option<Tier>) -> &'static str {
    match tier {
        Some(Tier::Read) => "✓ read-only",
        Some(Tier::WriteLocal) => "⚠ writes under this directory",
        Some(Tier::WriteWide) => "⚠ write-wide",
        Some(Tier::Privileged) => "⛔ privileged",
        None => "⚠ risk unknown (no parser yet)",
    }
}

/// Control characters and bidi overrides in a command are shown as escapes,
/// so a filename cannot erase or reorder what the user is confirming.
pub fn display(cmd: &str) -> String {
    let mut out = String::with_capacity(cmd.len());
    for c in cmd.chars() {
        let hide = c.is_control()
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if hide {
            let _ = write!(out, "\\u{{{:x}}}", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

fn render(p: &Proposal, tier: Option<Tier>) -> String {
    let run_key = if !p.placeholders.is_empty() {
        "[⏎] fill in at prompt"
    } else {
        match confirm_for(tier) {
            Confirm::Enter => "[⏎] run",
            Confirm::Y => "[y] run",
            Confirm::TypedYes => "[y] run (type yes)",
        }
    };
    // The model's warnings are safety notes: always on screen, not behind `?`.
    let mut s = format!("  {}\n  {}\n", display(&p.command), badge(tier));
    for w in &p.warnings {
        let _ = writeln!(s, "  ⚠ {w}");
    }
    if !p.placeholders.is_empty() {
        let _ = writeln!(s, "  fill in: {}", p.placeholders.join(", "));
    }
    let _ = writeln!(
        s,
        "  {run_key}  [r] refine  [?] explain  [c] copy  [Tab] to prompt  [q] quit"
    );
    s
}

fn explain(p: &Proposal) -> String {
    format!("  {}\n", p.explanation)
}

/// Show the proposal and wait for a decision. Ignores keys that mean nothing.
pub fn menu(t: &mut dyn Terminal, p: &Proposal, tier: Option<Tier>) -> io::Result<Outcome> {
    // A command with placeholders cannot run as-is: the run keys hand it to
    // the prompt instead, and the menu stays so ? and r still work.
    let fill = !p.placeholders.is_empty();
    let need = if fill {
        Confirm::Enter
    } else {
        confirm_for(tier)
    };
    let cmd = || p.command.clone();
    let run = || {
        if fill {
            Outcome::Prompt(cmd())
        } else {
            Outcome::Run(cmd())
        }
    };
    t.write(&render(p, tier))?;
    loop {
        // Caps lock or an emphatic Y should still work.
        let key = match t.key()? {
            Key::Char(c) => Key::Char(c.to_ascii_lowercase()),
            k => k,
        };
        match key {
            Key::Enter if need == Confirm::Enter => return Ok(run()),
            Key::Enter => t.write("  this command needs y to run\n")?,
            Key::Char('y') if need == Confirm::Y => return Ok(run()),
            Key::Char('y') if need == Confirm::TypedYes => match t.line("  type yes to run: ")? {
                Some(s) if s.trim() == "yes" => return Ok(run()),
                _ => t.write("  not run\n")?,
            },
            Key::Char('y') => return Ok(run()),
            Key::Char('r') => match t.line("  refine: ")? {
                Some(s) if !s.trim().is_empty() => return Ok(Outcome::Refine(s.trim().to_owned())),
                _ => {}
            },
            Key::Char('?') => t.write(&explain(p))?,
            Key::Char('c') => return Ok(Outcome::Copy(cmd())),
            Key::Tab => return Ok(Outcome::Prompt(cmd())),
            Key::Char('q') | Key::Esc | Key::CtrlC => return Ok(Outcome::Quit),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scripted {
        keys: Vec<Key>,
        lines: Vec<Option<String>>,
        out: String,
    }

    impl Scripted {
        fn new(keys: &[Key], lines: &[Option<&str>]) -> Self {
            Self {
                keys: keys.iter().rev().copied().collect(),
                lines: lines.iter().rev().map(|l| l.map(str::to_owned)).collect(),
                out: String::new(),
            }
        }
    }

    impl Terminal for Scripted {
        fn key(&mut self) -> io::Result<Key> {
            Ok(self
                .keys
                .pop()
                .expect("menu asked for more keys than scripted"))
        }
        fn line(&mut self, prompt: &str) -> io::Result<Option<String>> {
            self.out.push_str(prompt);
            Ok(self
                .lines
                .pop()
                .expect("menu asked for more lines than scripted"))
        }
        fn write(&mut self, s: &str) -> io::Result<()> {
            self.out.push_str(s);
            Ok(())
        }
    }

    fn proposal() -> Proposal {
        Proposal {
            command: "rm -rf build".into(),
            explanation: "removes the build dir".into(),
            warnings: vec!["destructive".into()],
            placeholders: vec![],
        }
    }

    #[test]
    fn enter_runs_read_tier_only() {
        let mut t = Scripted::new(&[Key::Enter], &[]);
        assert_eq!(
            menu(&mut t, &proposal(), Some(Tier::Read)).unwrap(),
            Outcome::Run("rm -rf build".into())
        );
        assert!(t.out.contains("✓ read-only") && t.out.contains("[⏎] run"));
        // Warnings show without pressing ?; the explanation does not.
        assert!(t.out.contains("⚠ destructive") && !t.out.contains("removes the build dir"));

        // Unknown tier rounds up: Enter is refused, y runs.
        let mut t = Scripted::new(&[Key::Enter, Key::Char('y')], &[]);
        assert_eq!(
            menu(&mut t, &proposal(), None).unwrap(),
            Outcome::Run("rm -rf build".into())
        );
        assert!(t.out.contains("needs y to run") && t.out.contains("risk unknown"));
    }

    #[test]
    fn privileged_needs_typed_yes() {
        let mut t = Scripted::new(
            &[Key::Char('y'), Key::Char('y'), Key::Char('q')],
            &[Some("no"), Some("yes")],
        );
        assert_eq!(
            menu(&mut t, &proposal(), Some(Tier::Privileged)).unwrap(),
            Outcome::Run("rm -rf build".into())
        );
        assert!(t.out.contains("not run"));
    }

    #[test]
    fn explain_refine_copy_prompt_quit() {
        let mut t = Scripted::new(
            &[Key::Char('?'), Key::Other, Key::Char('r')],
            &[Some(" use trash ")],
        );
        assert_eq!(
            menu(&mut t, &proposal(), None).unwrap(),
            Outcome::Refine("use trash".into())
        );
        assert!(t.out.contains("removes the build dir") && t.out.contains("⚠ destructive"));

        // Empty refinement goes back to the menu.
        let mut t = Scripted::new(&[Key::Char('r'), Key::Char('c')], &[Some("")]);
        assert_eq!(
            menu(&mut t, &proposal(), None).unwrap(),
            Outcome::Copy("rm -rf build".into())
        );

        let mut t = Scripted::new(&[Key::Tab], &[]);
        assert_eq!(
            menu(&mut t, &proposal(), None).unwrap(),
            Outcome::Prompt("rm -rf build".into())
        );

        let mut t = Scripted::new(&[Key::Char('Y')], &[]);
        assert_eq!(
            menu(&mut t, &proposal(), None).unwrap(),
            Outcome::Run("rm -rf build".into())
        );

        for k in [Key::Char('q'), Key::Char('Q'), Key::Esc, Key::CtrlC] {
            let mut t = Scripted::new(&[k], &[]);
            assert_eq!(menu(&mut t, &proposal(), None).unwrap(), Outcome::Quit);
        }
    }

    #[test]
    fn placeholders_go_to_prompt_but_keep_the_menu() {
        let p = Proposal {
            command: "ssh <user>@<host>".into(),
            explanation: "logs in".into(),
            warnings: vec![],
            placeholders: vec!["user".into(), "host".into()],
        };
        let mut t = Scripted::new(&[Key::Char('?'), Key::Enter], &[]);
        assert_eq!(
            menu(&mut t, &p, None).unwrap(),
            Outcome::Prompt("ssh <user>@<host>".into())
        );
        assert!(t.out.contains("fill in: user, host") && t.out.contains("logs in"));

        let mut t = Scripted::new(&[Key::Char('r')], &[Some("the host is nas.local")]);
        assert_eq!(
            menu(&mut t, &p, None).unwrap(),
            Outcome::Refine("the host is nas.local".into())
        );
    }

    #[test]
    fn display_escapes_control_and_bidi() {
        assert_eq!(display("ls \u{1b}[2K\u{202e}x"), "ls \\u{1b}[2K\\u{202e}x");
        assert_eq!(display("ls 'kéynote 2024.mov'"), "ls 'kéynote 2024.mov'");
    }
}
