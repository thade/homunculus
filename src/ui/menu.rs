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
    /// Whether ANSI colour and weight escapes are wanted. Off by default so
    /// a test or a pipe sees plain text.
    fn colour(&self) -> bool {
        false
    }
    /// Columns across. Rows wider than this are wrapped by the menu, so the
    /// gutter bar follows them; the terminal's own wrap would leave it behind.
    fn width(&self) -> usize {
        80
    }
}

/// ANSI styling, or plain text when colour is off. Every escape the menu
/// emits goes through here, so turning colour off leaves no trace.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    on: bool,
}

impl Style {
    pub fn new(on: bool) -> Self {
        Self { on }
    }

    fn paint(self, code: &str, s: &str) -> String {
        if self.on {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_owned()
        }
    }

    fn bold(self, s: &str) -> String {
        self.paint("1", s)
    }
    fn dim(self, s: &str) -> String {
        self.paint("2", s)
    }
    fn yellow(self, s: &str) -> String {
        self.paint("33", s)
    }
    fn cyan(self, s: &str) -> String {
        self.paint("36", s)
    }

    /// The tier's colour: green for read-only, red for privileged, yellow
    /// for anything that writes or is unknown.
    fn tier(self, tier: Option<Tier>, s: &str) -> String {
        match tier {
            Some(Tier::Read) => self.paint("32", s),
            Some(Tier::Privileged) => self.paint("31", s),
            Some(Tier::WriteLocal | Tier::WriteWide) | None => self.yellow(s),
        }
    }

    /// A key hint: the key stands out, the label recedes.
    fn key(self, k: &str, label: &str) -> String {
        format!("{} {}", self.bold(&self.cyan(k)), self.dim(label))
    }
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

/// Lines written after the menu (the explanation, prompts, refusals) are
/// indented to sit under the body text, past the gutter bar.
const INDENT: &str = "   ";

/// Columns a character takes. Everything the menu draws is treated as one
/// column wide; the badge glyphs may be two in some fonts, which costs a
/// column of slack at the edge, not a wrong wrap.
fn cols(s: &str) -> usize {
    s.chars().count()
}

/// Breaks `s` into pieces at most `room` columns wide, at spaces where it
/// can and mid-word where one word is wider than the room. Spaces at a break
/// are dropped; the rest of the text is kept as it was.
fn wrap(s: &str, room: usize) -> Vec<String> {
    let room = room.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for word in s.split(' ') {
        if used > 0 && used + 1 + cols(word) > room {
            lines.push(std::mem::take(&mut line));
            used = 0;
        } else if used > 0 || !line.is_empty() {
            line.push(' ');
            used += 1;
        }
        for c in word.chars() {
            if used >= room {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            line.push(c);
            used += 1;
        }
    }
    lines.push(line);
    lines
}

/// Packs items of the given widths into lines at most `room` wide, `gap`
/// columns apart, never splitting an item (one wider than the room overflows
/// alone). Each line is the indices on it.
fn pack(widths: &[usize], gap: usize, room: usize) -> Vec<Vec<usize>> {
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut used = 0;
    for (i, &w) in widths.iter().enumerate() {
        if used > 0 && used + gap + w <= room {
            used += gap + w;
            lines.last_mut().unwrap().push(i);
        } else {
            used = w;
            lines.push(vec![i]);
        }
    }
    lines
}

/// The gutter bar is three columns: a space, the bar, a space.
const GUTTER: usize = 3;

/// Continuation lines of a wrapped row are set in by this much, so a row
/// that wraps reads as one row and not as two.
const HANG: usize = 2;

/// The menu: a tier-coloured bar down the left, then the command, the badge,
/// a row per warning, a blank row, and the key hints. Rows are wrapped to
/// `width` so the bar runs down every line, and the hints wrap between keys.
pub fn render(p: &Proposal, tier: Option<Tier>, st: Style, width: usize) -> String {
    let bar = format!(" {} ", st.tier(tier, "▌"));
    let room = width.saturating_sub(GUTTER).max(1);
    let mut s = String::new();
    let mut row = |text: &str, paint: &dyn Fn(&str) -> String| {
        let mut pieces = wrap(text, room).into_iter();
        let first = pieces.next().unwrap_or_default();
        s.push_str(&bar);
        s.push_str(&paint(&first));
        s.push('\n');
        // The rest is wrapped again, narrower, under the hanging indent.
        let rest: Vec<String> = pieces.collect();
        if !rest.is_empty() {
            for piece in wrap(&rest.join(" "), room.saturating_sub(HANG).max(1)) {
                s.push_str(&bar);
                s.push_str(&" ".repeat(HANG));
                s.push_str(&paint(&piece));
                s.push('\n');
            }
        }
    };
    row(&display(&p.command), &|t| st.bold(t));
    row(badge(tier), &|t| st.tier(tier, t));
    // The model's warnings are safety notes: always on screen, not behind `?`.
    // They tend to be sentences, so each gets its own row under the badge.
    for w in &p.warnings {
        row(&format!("⚠ {w}"), &|t| st.yellow(t));
    }
    if !p.placeholders.is_empty() {
        row(&format!("fill in: {}", p.placeholders.join(", ")), &|t| st.dim(t));
    }
    row("", &|t| t.to_owned());

    let run = if !p.placeholders.is_empty() {
        ("⏎", "fill in at prompt")
    } else {
        match confirm_for(tier) {
            Confirm::Enter => ("⏎", "run"),
            Confirm::Y => ("y", "run"),
            Confirm::TypedYes => ("y", "run (type yes)"),
        }
    };
    let hints = [
        run,
        ("r", "refine"),
        ("?", "explain"),
        ("c", "copy"),
        ("⇥", "prompt"),
        ("q", "quit"),
    ];
    let widths: Vec<usize> = hints.iter().map(|(k, l)| cols(k) + 1 + cols(l)).collect();
    for line in pack(&widths, 2, room) {
        let hint: Vec<String> = line.iter().map(|&i| st.key(hints[i].0, hints[i].1)).collect();
        s.push_str(&bar);
        s.push_str(&hint.join("  "));
        s.push('\n');
    }
    s
}

/// The explanation, indented under the body and wrapped like it.
fn explain(p: &Proposal, width: usize) -> String {
    let room = width.saturating_sub(INDENT.len()).max(1);
    let mut s = String::new();
    for piece in wrap(&p.explanation, room) {
        s.push_str(INDENT);
        s.push_str(&piece);
        s.push('\n');
    }
    s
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
    let st = Style::new(t.colour());
    let width = t.width();
    t.write(&render(p, tier, st, width))?;
    let needs_y = format!("{INDENT}{}\n", st.dim("this command needs y to run"));
    let not_run = format!("{INDENT}{}\n", st.dim("not run"));
    let yes_prompt = format!("{INDENT}{}", st.dim("type yes to run: "));
    let refine_prompt = format!("{INDENT}{}", st.dim("refine: "));
    loop {
        // Caps lock or an emphatic Y should still work.
        let key = match t.key()? {
            Key::Char(c) => Key::Char(c.to_ascii_lowercase()),
            k => k,
        };
        match key {
            Key::Enter if need == Confirm::Enter => return Ok(run()),
            Key::Enter => t.write(&needs_y)?,
            Key::Char('y') if need == Confirm::Y => return Ok(run()),
            Key::Char('y') if need == Confirm::TypedYes => match t.line(&yes_prompt)? {
                Some(s) if s.trim() == "yes" => return Ok(run()),
                _ => t.write(&not_run)?,
            },
            Key::Char('y') => return Ok(run()),
            Key::Char('r') => match t.line(&refine_prompt)? {
                Some(s) if !s.trim().is_empty() => return Ok(Outcome::Refine(s.trim().to_owned())),
                _ => {}
            },
            Key::Char('?') => t.write(&explain(p, width))?,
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
    }

    impl Scripted {
        fn new(keys: &[Key], lines: &[Option<&str>]) -> Self {
            Self {
                keys: keys.iter().rev().copied().collect(),
                lines: lines.iter().rev().map(|l| l.map(str::to_owned)).collect(),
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
        fn line(&mut self, _prompt: &str) -> io::Result<Option<String>> {
            Ok(self
                .lines
                .pop()
                .expect("menu asked for more lines than scripted"))
        }
        fn write(&mut self, _s: &str) -> io::Result<()> {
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

        // Unknown tier rounds up: Enter is refused, y runs.
        let mut t = Scripted::new(&[Key::Enter, Key::Char('y')], &[]);
        assert_eq!(
            menu(&mut t, &proposal(), None).unwrap(),
            Outcome::Run("rm -rf build".into())
        );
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

        let mut t = Scripted::new(&[Key::Char('r')], &[Some("the host is nas.local")]);
        assert_eq!(
            menu(&mut t, &p, None).unwrap(),
            Outcome::Refine("the host is nas.local".into())
        );
    }

    #[test]
    fn wrap_breaks_at_spaces_and_cuts_long_words() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a abcdefgh b", 5), ["a", "abcde", "fgh b"]);
        assert_eq!(wrap("", 5), [""]);
        assert_eq!(wrap("fits", 5), ["fits"]);
    }

    #[test]
    fn every_rendered_line_fits_the_width() {
        let p = Proposal {
            command: "find . -name '*.log' -mtime +30 -not -path './node_modules/*' -print0 | xargs -0 rm -v".into(),
            explanation: "x".into(),
            warnings: vec!["deletes every log file older than thirty days under this directory".into()],
            placeholders: vec!["user".into(), "host".into()],
        };
        // A terminal narrower than one hint overflows by design: pack never splits.
        for width in [24, 36, 50, 80] {
            let out = render(&p, Some(Tier::Privileged), Style::new(false), width);
            for line in out.lines() {
                assert!(cols(line) <= width, "{width}: {line:?} is {} wide", cols(line));
            }
            assert!(out.contains("xargs"), "the command survives wrapping");
        }
    }

    #[test]
    fn display_escapes_control_and_bidi() {
        assert_eq!(display("ls \u{1b}[2K\u{202e}x"), "ls \\u{1b}[2K\\u{202e}x");
        assert_eq!(display("ls 'kéynote 2024.mov'"), "ls 'kéynote 2024.mov'");
    }
}
