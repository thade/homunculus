//! Proposal in, decision out. No terminal code here.

use std::fmt::Write as _;
use std::io;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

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
    /// Columns across, asked for each time something is drawn so a resize
    /// is honoured. Rows wider than this are wrapped by the menu, so the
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
        Some(Tier::Privileged) => "‼ privileged",
        None => "⚠ risk unknown (no parser yet)",
    }
}

/// Control characters and bidi overrides in model text are shown as escapes,
/// so a filename cannot erase or reorder what the user is confirming. Applies
/// to the command and to everything else the model wrote: warnings,
/// placeholders, the explanation.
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
pub const INDENT: &str = "   ";

/// The gutter is those same columns: a space, the bar, a space.
const GUTTER: usize = INDENT.len();

/// Continuation lines of a wrapped row are set in by this much, so a row
/// that wraps reads as one row and not as two.
const HANG: usize = 2;

/// Columns a string takes on screen. Wide glyphs count two; the badge signs
/// are counted as one, which some terminal fonts draw as two.
fn cols(s: &str) -> usize {
    s.width()
}

/// Breaks `s` into pieces: the first at most `first` columns wide, the rest
/// at most `rest`. Breaks fall at spaces where they can; a word wider than a
/// whole line is cut where it stands. A space at a break is dropped and
/// nothing is ever added, so the pieces of a cut word glue back together as
/// written: this is the command the user is confirming.
fn wrap(s: &str, first: usize, rest: usize) -> Vec<String> {
    let rest = rest.max(1);
    let mut room = first.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for word in s.split(' ') {
        if used > 0 {
            let w = cols(word);
            if used + 1 + w > room && w <= rest {
                lines.push(std::mem::take(&mut line));
                used = 0;
                room = rest;
            } else {
                line.push(' ');
                used += 1;
            }
        }
        for c in word.chars() {
            let cw = c.width().unwrap_or(0);
            if used > 0 && used + cw > room {
                lines.push(std::mem::take(&mut line));
                used = 0;
                room = rest;
            }
            line.push(c);
            used += cw;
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

/// One row under the bar: escaped, wrapped to `room` with the hanging indent
/// on continuation lines, each line painted and prefixed.
fn row(out: &mut String, bar: &str, text: &str, room: usize, paint: &dyn Fn(&str) -> String) {
    let pieces = wrap(&display(text), room, room.saturating_sub(HANG));
    for (i, piece) in pieces.iter().enumerate() {
        out.push_str(bar);
        if i > 0 {
            out.push_str(&" ".repeat(HANG));
        }
        out.push_str(&paint(piece));
        out.push('\n');
    }
}

fn bar(tier: Option<Tier>, st: Style) -> String {
    format!(" {} ", st.tier(tier, "▌"))
}

/// The proposal itself: the command, the badge, a row per warning, and the
/// placeholders if any, each under the bar. This is what every path that
/// shows a proposal draws, with or without the menu's keys after it.
pub fn body(p: &Proposal, tier: Option<Tier>, st: Style, width: usize) -> String {
    let bar = bar(tier, st);
    let room = width.saturating_sub(GUTTER).max(1);
    let mut s = String::new();
    row(&mut s, &bar, &p.command, room, &|t| st.bold(t));
    row(&mut s, &bar, badge(tier), room, &|t| st.tier(tier, t));
    // The model's warnings are safety notes: always on screen, not behind `?`.
    // They tend to be sentences, so each gets its own row under the badge.
    for w in &p.warnings {
        row(&mut s, &bar, &format!("⚠ {w}"), room, &|t| st.yellow(t));
    }
    if !p.placeholders.is_empty() {
        let fill = format!("fill in: {}", p.placeholders.join(", "));
        row(&mut s, &bar, &fill, room, &|t| st.dim(t));
    }
    s
}

/// The menu: the body, a blank row, and the key hints, which wrap between
/// keys and never inside one.
pub fn render(p: &Proposal, tier: Option<Tier>, st: Style, width: usize) -> String {
    let bar = bar(tier, st);
    let room = width.saturating_sub(GUTTER).max(1);
    let mut s = body(p, tier, st, width);
    s.push_str(&bar);
    s.push('\n');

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
        let hint: Vec<String> = line
            .iter()
            .map(|&i| st.key(hints[i].0, hints[i].1))
            .collect();
        s.push_str(&bar);
        s.push_str(&hint.join("  "));
        s.push('\n');
    }
    s
}

/// The explanation, indented under the body and wrapped like it.
pub fn explain(p: &Proposal, width: usize) -> String {
    let room = width.saturating_sub(GUTTER).max(1);
    let mut s = String::new();
    for piece in wrap(&display(&p.explanation), room, room) {
        s.push_str(INDENT);
        s.push_str(&piece);
        s.push('\n');
    }
    s
}

/// A line after the menu, a prompt or a refusal: dim, under the body. No
/// newline, so it serves as a prompt too.
pub fn note(st: Style, s: &str) -> String {
    format!("{INDENT}{}", st.dim(s))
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
    t.write(&render(p, tier, st, t.width()))?;
    loop {
        // Caps lock or an emphatic Y should still work.
        let key = match t.key()? {
            Key::Char(c) => Key::Char(c.to_ascii_lowercase()),
            k => k,
        };
        match key {
            Key::Enter if need == Confirm::Enter => return Ok(run()),
            Key::Enter => t.write(&(note(st, "this command needs y to run") + "\n"))?,
            Key::Char('y') if need == Confirm::Y => return Ok(run()),
            Key::Char('y') if need == Confirm::TypedYes => {
                match t.line(&note(st, "type yes to run: "))? {
                    Some(s) if s.trim() == "yes" => return Ok(run()),
                    _ => t.write(&(note(st, "not run") + "\n"))?,
                }
            }
            Key::Char('y') => return Ok(run()),
            Key::Char('r') => match t.line(&note(st, "refine: "))? {
                Some(s) if !s.trim().is_empty() => {
                    return Ok(Outcome::Refine(s.trim().to_owned()));
                }
                _ => {}
            },
            // The width is asked again: the menu may have sat open through a resize.
            Key::Char('?') => t.write(&explain(p, t.width()))?,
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

    /// The menu as text: no colour, a classic width.
    fn plain(p: &Proposal, tier: Option<Tier>) -> String {
        render(p, tier, Style::new(false), 80)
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

    // The safety text is checked for presence, never for layout.

    #[test]
    fn warnings_show_unasked_and_the_explanation_waits_for_a_key() {
        let out = plain(&proposal(), None);
        assert!(out.contains("destructive"));
        assert!(!out.contains("removes the build dir"));
        assert!(out.contains("risk unknown"));
        assert!(explain(&proposal(), 80).contains("removes the build dir"));
    }

    #[test]
    fn the_run_hint_matches_the_tier() {
        assert!(plain(&proposal(), Some(Tier::Read)).contains("⏎ run"));
        let unknown = plain(&proposal(), None);
        assert!(unknown.contains("y run") && !unknown.contains("⏎ run"));
        assert!(plain(&proposal(), Some(Tier::Privileged)).contains("type yes"));

        let p = Proposal {
            placeholders: vec!["host".into()],
            ..proposal()
        };
        let fill = plain(&p, Some(Tier::Read));
        assert!(fill.contains("fill in at prompt") && fill.contains("fill in: host"));
    }

    #[test]
    fn model_text_is_escaped_wherever_it_is_drawn() {
        let p = Proposal {
            command: "ls \u{1b}[2K".into(),
            explanation: "a\u{1b}[2Ab".into(),
            warnings: vec!["x\u{1b}[2Ky".into()],
            placeholders: vec!["h\u{202e}".into()],
        };
        let out = plain(&p, None) + &explain(&p, 80);
        assert!(!out.contains('\u{1b}') && !out.contains('\u{202e}'));
        assert!(out.contains("\\u{1b}") && out.contains("\\u{202e}"));
    }

    #[test]
    fn wrap_breaks_at_spaces_and_cuts_long_words_without_adding_any() {
        assert_eq!(wrap("one two three", 7, 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefghij", 4, 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("", 5, 5), [""]);
        assert_eq!(wrap("fits", 5, 5), ["fits"]);
        assert_eq!(wrap("a b", 1, 1), ["a", "b"]);
        // Continuation lines may be narrower than the first.
        assert_eq!(wrap("one two three", 7, 5), ["one two", "three"]);
        // Wide glyphs count two columns.
        assert_eq!(wrap("日本語 テスト", 6, 6), ["日本語", "テスト"]);

        // A cut word gains no space: the pieces glue back to what was written.
        let url = "curl https://example.com/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let pieces = wrap(url, 20, 18);
        assert_eq!(pieces.concat(), url);
        assert!(cols(&pieces[0]) <= 20);
        assert!(pieces[1..].iter().all(|p| cols(p) <= 18));
    }

    #[test]
    fn every_rendered_line_fits_the_width() {
        let p = Proposal {
            command: "find . -name '*.log' -mtime +30 -not -path './node_modules/*' -print0 | xargs -0 rm -v".into(),
            explanation: "removes every log file older than thirty days under this directory, printing each name".into(),
            warnings: vec![
                "deletes every log file older than thirty days under this directory".into(),
                "删除三十天前的所有日志文件，无法撤销".into(),
            ],
            placeholders: vec!["user".into(), "host".into()],
        };
        // A terminal narrower than one hint overflows by design: pack never splits.
        for width in [24, 36, 50, 80] {
            let out =
                render(&p, Some(Tier::Privileged), Style::new(false), width) + &explain(&p, width);
            for line in out.lines() {
                assert!(
                    cols(line) <= width,
                    "{width}: {line:?} is {} wide",
                    cols(line)
                );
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
