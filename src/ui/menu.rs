//! Proposal in, decision out. No terminal code here.

use std::fmt::Write as _;
use std::io;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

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
    /// Throws away keys pressed but not yet read. The menu calls this so that
    /// only a key pressed with the proposal on screen can answer it.
    fn discard_input(&mut self) -> io::Result<()>;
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

/// Unicode's default-ignorable code points: the characters a renderer shows
/// as nothing, which is what makes them dangerous in a path. Bidi controls,
/// zero-width spaces and joiners, the soft hyphen, the Hangul fillers, tag
/// characters and the rest, as the Default_Ignorable_Code_Point property
/// lists them (Unicode 15), by range so a case is not missed for want of a
/// name. The variation selectors are among them: they only change how the
/// glyph before them is drawn, as in ⚠️, but they are still bytes in a path,
/// so `prose` keeps them and a command shows them.
fn ignorable(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{034f}'
            | '\u{061c}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fff8}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

/// What the terminal would not show, or would show as something it is not:
/// control characters, the line and paragraph separators, the Unicode spaces
/// other than the space itself (they look like one but are not one to the
/// shell), the default-ignorable characters, the braille blank, which draws
/// as nothing, and the interlinear annotation characters, which a terminal
/// drops. Combining marks are not hidden, so accented text still reads.
fn hidden(c: char) -> bool {
    c.is_control()
        || (c.is_whitespace() && c != ' ')
        || ignorable(c)
        || matches!(c, '\u{2800}' | '\u{fff9}'..='\u{fffb}')
}

/// `s` with every hidden character shown as `\u{..}`, except those `keep`
/// says to pass.
fn escape(s: &str, keep: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if hidden(c) && !keep(c) {
            let _ = write!(out, "\\u{{{:x}}}", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

/// Model text as the user confirms it: every hidden character is shown as
/// an escape, so a filename cannot erase, reorder or hide part of what is on
/// screen. A zero-width character inside a path looks like nothing but names
/// a different file. Commands go through this as written, a line at a time;
/// prose goes through `prose`.
fn display(cmd: &str) -> String {
    escape(cmd, |_| false)
}

/// The command for printing where it will be pasted or captured rather than
/// confirmed: line breaks and tabs stay literal, so a multi-line command
/// still works when pasted, and everything else hidden is escaped. Also says
/// whether anything was escaped, so the caller can warn that the text is
/// not exact.
pub fn pasteable(cmd: &str) -> (String, bool) {
    let shown = escape(cmd, |c| matches!(c, '\n' | '\t'));
    let escaped = shown != cmd;
    (shown, escaped)
}

/// Lines written after the menu (the explanation, prompts, refusals) are
/// indented to sit under the body text, past the gutter bar.
const INDENT: &str = "   ";

/// The gutter is those same columns: a space, the bar, a space.
const GUTTER: usize = INDENT.len();

/// Continuation lines of a wrapped row are set in by this much, so a row
/// that wraps reads as one row and not as two. A command's later lines put
/// `BREAK` and a space in the same columns instead.
const HANG: usize = 2;

/// Marks a row that starts a new line of a multi-line command, drawn dim
/// where a wrapped row has its hanging indent: an indented line cannot pass
/// for a wrapped one, and a line that reads like the badge cannot pass for
/// the badge. One column wide, as `HANG` leaves room for it and a space.
const BREAK: &str = "↵";

/// Marks a line that ends inside a word, so a path cut in two cannot pass
/// for two arguments. Dim, and not a character a command would contain.
const CUT: &str = "↩";

/// Columns a string takes on screen. Wide glyphs count two; the badge signs
/// are counted as one, which some terminal fonts draw as two.
fn cols(s: &str) -> usize {
    s.width()
}

/// Prose from the model (warnings, placeholders, the explanation), with its
/// own line breaks and tabs folded to spaces so the wrap decides the layout,
/// then escaped like a command, except that the zero-width joiners and the
/// variation selectors pass: they are ordinary parts of Persian and Indic
/// text and of emoji, and prose is read, not run. Commands are never
/// folded: they are shown as written.
pub fn prose(s: &str) -> String {
    let folded = s.split_whitespace().collect::<Vec<_>>().join(" ");
    escape(&folded, |c| {
        matches!(
            c,
            '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}'
        )
    })
}

/// One line of wrapped text. `cut` says it ends inside a word, and the
/// caller draws the mark.
#[derive(Debug, PartialEq, Eq)]
struct Piece {
    text: String,
    cut: bool,
}

struct Wrapper {
    pieces: Vec<Piece>,
    line: String,
    used: usize,
    room: usize,
    rest: usize,
}

impl Wrapper {
    fn flush(&mut self, cut: bool) {
        self.pieces.push(Piece {
            text: std::mem::take(&mut self.line),
            cut,
        });
        self.used = 0;
        self.room = self.rest;
    }
}

/// Breaks `s` into pieces: the first at most `first` columns wide, the rest
/// at most `rest`. Breaks fall at spaces where they can; a word wider than a
/// whole line is cut where it stands, leaving a column for the cut mark. A
/// space at a break is dropped and nothing is ever added, so the pieces of
/// a cut word glue back together as written: this is the command the user
/// is confirming. Leading spaces are text, not breaks: in a heredoc or a
/// `python3 -c` the indent is meaning, so it is kept. Widths are by
/// grapheme, so an emoji with a variation selector counts as the two
/// columns it takes.
fn wrap(s: &str, first: usize, rest: usize) -> Vec<Piece> {
    let mut w = Wrapper {
        pieces: Vec::new(),
        line: String::new(),
        used: 0,
        room: first.max(1),
        rest: rest.max(1),
    };
    // The indent goes first as a word of its own, glued to the word after
    // it; every later word follows a space.
    let body = s.trim_start_matches(' ');
    let lead = &s[..s.len() - body.len()];
    let words = std::iter::once((false, lead))
        .chain(body.split(' ').enumerate().map(|(i, word)| (i > 0, word)));
    for (after_space, word) in words {
        let graphemes: Vec<(&str, usize)> = word.graphemes(true).map(|g| (g, cols(g))).collect();
        let mut left: usize = graphemes.iter().map(|(_, gw)| gw).sum();
        // Whether the space before this word is on the line: it is taken
        // back if the word then starts a line after all.
        let mut sep = false;
        if after_space && w.used > 0 {
            // A word that fits on a fresh line but not here starts one. One
            // wider than any line is cut where it stands, given room for a
            // space, a glyph and the mark; otherwise it too starts a line.
            if w.used + 1 + left > w.room && (left <= w.rest || w.used + 3 > w.room) {
                w.flush(false);
            } else {
                w.line.push(' ');
                w.used += 1;
                sep = true;
            }
        }
        for (placed, &(g, gw)) in graphemes.iter().enumerate() {
            // The rest of the word fits on this line: no mark needed.
            let limit = if w.used + left <= w.room {
                w.room
            } else {
                w.room.saturating_sub(1).max(1)
            };
            if w.used > 0 && w.used + gw > limit {
                let cut = placed > 0;
                if !cut && sep {
                    w.line.pop();
                }
                w.flush(cut);
            }
            w.line.push_str(g);
            w.used += gw;
            left -= gw;
        }
    }
    w.flush(false);
    w.pieces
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

/// `text`, already through `display` or `prose`, wrapped to `first` columns
/// on its first line and `rest` on the others, each line painted and set
/// after its prefix (`head` for the first, `tail` for the rest), and a cut
/// word marked. Every wrapped thing on screen is drawn through this.
fn lines(
    st: Style,
    text: &str,
    (first, rest): (usize, usize),
    (head, tail): (&str, &str),
    paint: &dyn Fn(&str) -> String,
) -> Vec<String> {
    wrap(text, first, rest)
        .iter()
        .enumerate()
        .map(|(i, piece)| {
            let prefix = if i == 0 { head } else { tail };
            let mut line = format!("{prefix}{}", paint(&piece.text));
            if piece.cut {
                line.push_str(&st.dim(CUT));
            }
            line
        })
        .collect()
}

/// One row under the bar, wrapped to `room` with the hanging indent on
/// continuation lines.
fn row(
    out: &mut String,
    st: Style,
    bar: &str,
    text: &str,
    room: usize,
    paint: &dyn Fn(&str) -> String,
) {
    row_from(out, st, bar, (bar, room), text, room, paint);
}

/// `row`, with the first line after `head` and `first` columns wide.
fn row_from(
    out: &mut String,
    st: Style,
    bar: &str,
    (head, first): (&str, usize),
    text: &str,
    room: usize,
    paint: &dyn Fn(&str) -> String,
) {
    let tail = format!("{bar}{}", " ".repeat(HANG));
    for line in lines(
        st,
        text,
        (first, room.saturating_sub(HANG)),
        (head, &tail),
        paint,
    ) {
        out.push_str(&line);
        out.push('\n');
    }
}

fn bar(tier: Option<Tier>, st: Style) -> String {
    format!(" {} ", st.tier(tier, "▌"))
}

/// The proposal itself: the command, the badge, a row per warning, and the
/// placeholders if any, each under the bar. Every path that shows a proposal
/// on a terminal draws this, with or without the menu's keys after it.
pub fn body(p: &Proposal, tier: Option<Tier>, st: Style, width: usize) -> String {
    let bar = bar(tier, st);
    let room = width.saturating_sub(GUTTER).max(1);
    let mut s = String::new();
    // A command with line breaks is drawn as it would be typed, a row per
    // line with its indent kept, and every line after the first starts with
    // the break mark where a wrapped row is set in. A line break at the very
    // end is nothing to draw.
    let after_break = format!("{bar}{} ", st.dim(BREAK));
    let lines = p.command.trim_end_matches('\n').split('\n');
    for (i, line) in lines.enumerate() {
        let head = if i == 0 {
            (bar.as_str(), room)
        } else {
            (after_break.as_str(), room.saturating_sub(HANG))
        };
        row_from(&mut s, st, &bar, head, &display(line), room, &|t| {
            st.bold(t)
        });
    }
    row(&mut s, st, &bar, badge(tier), room, &|t| st.tier(tier, t));
    // The model's warnings are safety notes: always on screen, not behind `?`.
    // They tend to be sentences, so each gets its own row under the badge.
    for w in &p.warnings {
        let text = format!("⚠ {}", prose(w));
        row(&mut s, st, &bar, &text, room, &|t| st.yellow(t));
    }
    if !p.placeholders.is_empty() {
        let fill = format!("fill in: {}", prose(&p.placeholders.join(", ")));
        row(&mut s, st, &bar, &fill, room, &|t| st.dim(t));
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

/// Lines under the body, past the bar: indented, wrapped to the width like
/// the rows.
fn under(st: Style, text: &str, width: usize, paint: &dyn Fn(&str) -> String) -> Vec<String> {
    let room = width.saturating_sub(GUTTER).max(1);
    lines(st, text, (room, room), (INDENT, INDENT), paint)
}

/// The explanation, indented under the body and wrapped like it. Prose, so
/// its own line breaks are folded; the wrap lays it out.
pub fn explain(p: &Proposal, st: Style, width: usize) -> String {
    under(st, &prose(&p.explanation), width, &|t| t.to_owned())
        .into_iter()
        .map(|line| line + "\n")
        .collect()
}

/// A line after the menu, a prompt or a refusal: dim, under the body, and
/// wrapped to the width like the rows. No newline after the last line, so
/// it serves as a prompt too.
pub fn note(st: Style, s: &str, width: usize) -> String {
    under(st, s, width, &|t| st.dim(t)).join("\n")
}

/// Writes a note as a line of its own, at the terminal's width now.
pub fn say(t: &mut dyn Terminal, st: Style, s: &str) -> io::Result<()> {
    let width = t.width();
    t.write(&(note(st, s, width) + "\n"))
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
    // The model call takes seconds; a key pressed during it answers nothing.
    t.discard_input()?;
    t.write(&render(p, tier, st, t.width()))?;
    loop {
        // Caps lock or an emphatic Y should still work.
        let key = match t.key()? {
            Key::Char(c) => Key::Char(c.to_ascii_lowercase()),
            k => k,
        };
        match key {
            Key::Enter if need == Confirm::Enter => return Ok(run()),
            Key::Enter => say(t, st, "this command needs y to run")?,
            Key::Char('y') if need == Confirm::Y => return Ok(run()),
            Key::Char('y') if need == Confirm::TypedYes => {
                match t.line(&note(st, "type yes to run: ", t.width()))? {
                    Some(s) if s.trim() == "yes" => return Ok(run()),
                    _ => {
                        t.discard_input()?;
                        say(t, st, "not run")?;
                    }
                }
            }
            Key::Char('y') => return Ok(run()),
            Key::Char('r') => match t.line(&note(st, "refine: ", t.width()))? {
                Some(s) if !s.trim().is_empty() => {
                    return Ok(Outcome::Refine(s.trim().to_owned()));
                }
                // Text pasted along with the `r` was meant for the line, and
                // must not be read as menu keys now.
                _ => t.discard_input()?,
            },
            // The width is asked again: the menu may have sat open through a resize.
            Key::Char('?') => t.write(&explain(p, st, t.width()))?,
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
        /// Pressed before the menu asked: read first unless discarded.
        early: Vec<Key>,
        /// Become `early` when a line is read.
        with_line: Vec<Key>,
    }

    impl Scripted {
        fn new(keys: &[Key], lines: &[Option<&str>]) -> Self {
            Self {
                keys: keys.iter().rev().copied().collect(),
                lines: lines.iter().rev().map(|l| l.map(str::to_owned)).collect(),
                early: vec![],
                with_line: vec![],
            }
        }
    }

    impl Terminal for Scripted {
        fn key(&mut self) -> io::Result<Key> {
            if let Some(k) = self.early.pop() {
                return Ok(k);
            }
            Ok(self
                .keys
                .pop()
                .expect("menu asked for more keys than scripted"))
        }
        fn discard_input(&mut self) -> io::Result<()> {
            self.early.clear();
            Ok(())
        }
        fn line(&mut self, _prompt: &str) -> io::Result<Option<String>> {
            self.early.append(&mut self.with_line);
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
    fn keys_pressed_before_the_menu_asked_do_not_answer_it() {
        // While the model was thinking.
        let mut t = Scripted::new(&[Key::Char('q')], &[]);
        t.early = vec![Key::Char('y')];
        assert_eq!(menu(&mut t, &proposal(), None).unwrap(), Outcome::Quit);

        // Pasted along with a key that then read an empty line.
        for (key, tier) in [('r', None), ('y', Some(Tier::Privileged))] {
            let mut t = Scripted::new(&[Key::Char(key), Key::Char('q')], &[Some("")]);
            t.with_line = vec![Key::Char('c')];
            assert_eq!(menu(&mut t, &proposal(), tier).unwrap(), Outcome::Quit);
        }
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
        assert!(explain(&proposal(), Style::new(false), 80).contains("removes the build dir"));
    }

    #[test]
    fn the_run_hint_matches_the_tier() {
        let hint = |tier| {
            let out = plain(&proposal(), tier);
            let enter = out.contains("⏎ run");
            let y = out.contains("y run") && !out.contains("y run (type yes)");
            let yes = out.contains("y run (type yes)");
            assert_eq!(enter as u8 + y as u8 + yes as u8, 1, "{tier:?}: {out}");
            (enter, y, yes)
        };
        assert_eq!(hint(Some(Tier::Read)), (true, false, false));
        assert_eq!(hint(Some(Tier::WriteLocal)), (true, false, false));
        assert_eq!(hint(Some(Tier::WriteWide)), (false, true, false));
        assert_eq!(hint(Some(Tier::Privileged)), (false, false, true));
        assert_eq!(hint(None), (false, true, false));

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
        let out = plain(&p, None) + &explain(&p, Style::new(false), 80);
        assert!(!out.contains('\u{1b}') && !out.contains('\u{202e}'));
        assert!(out.contains("\\u{1b}") && out.contains("\\u{202e}"));
    }

    #[test]
    fn prose_folds_its_own_line_breaks_and_commands_keep_theirs() {
        let p = Proposal {
            command: "echo a\tb".into(),
            explanation: "First line.\nSecond line.\tTabbed.".into(),
            warnings: vec!["one\ntwo".into()],
            ..proposal()
        };
        let out = plain(&p, None) + &explain(&p, Style::new(false), 80);
        assert!(out.contains("First line. Second line. Tabbed."));
        assert!(out.contains("one two"));
        assert!(!out.contains("\\u{a}"));
        // The tab in the command is shown as what it is.
        assert!(out.contains("echo a\\u{9}b"));
    }

    /// The texts of the pieces, for the cases where no word is cut.
    fn texts(s: &str, first: usize, rest: usize) -> Vec<String> {
        wrap(s, first, rest)
            .into_iter()
            .inspect(|p| assert!(!p.cut, "{p:?} is marked cut"))
            .map(|p| p.text)
            .collect()
    }

    /// Every piece fits its line, counting the mark on a cut one.
    fn fits(pieces: &[Piece], first: usize, rest: usize) {
        for (i, p) in pieces.iter().enumerate() {
            let room = if i == 0 { first } else { rest };
            let width = cols(&p.text) + usize::from(p.cut);
            assert!(width <= room, "{p:?} is {width} wide in {room}");
        }
    }

    #[test]
    fn wrap_breaks_at_spaces() {
        assert_eq!(texts("one two three", 7, 7), ["one two", "three"]);
        assert_eq!(texts("", 5, 5), [""]);
        assert_eq!(texts("fits", 5, 5), ["fits"]);
        assert_eq!(texts("a b", 1, 1), ["a", "b"]);
        // Continuation lines may be narrower than the first.
        assert_eq!(texts("one two three", 7, 5), ["one two", "three"]);
        // Wide glyphs count two columns.
        assert_eq!(texts("日本語 テスト", 6, 6), ["日本語", "テスト"]);
        // Leading spaces are an indent and stay; other spaces are breaks.
        assert_eq!(texts("    echo x", 20, 20), ["    echo x"]);
        assert_eq!(texts("  echo xyz", 6, 6), ["  echo", "xyz"]);
        assert_eq!(texts("a  b", 4, 4), ["a  b"]);
    }

    #[test]
    fn wrap_cuts_long_words_marked_and_without_adding_anything() {
        let pieces = wrap("abcdefghij", 4, 4);
        assert_eq!(
            pieces
                .iter()
                .map(|p| (p.text.as_str(), p.cut))
                .collect::<Vec<_>>(),
            [("abc", true), ("def", true), ("ghij", false)]
        );

        // A cut word gains no space: the pieces glue back to what was written.
        let url = "curl https://example.com/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let pieces = wrap(url, 20, 18);
        let glued: String = pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(glued, url);
        assert!(pieces[0].cut);
        fits(&pieces, 20, 18);

        // A full line followed by a word wider than any line: no space is
        // pushed past the edge, the word starts the next line.
        let full = format!("{} {}", "a".repeat(77), "b".repeat(90));
        let pieces = wrap(&full, 77, 75);
        assert_eq!(pieces[0].text, "a".repeat(77));
        assert!(!pieces[0].cut);
        fits(&pieces, 77, 75);

        // An emoji with a variation selector is one grapheme two columns wide.
        let signs = "⚠️".repeat(30);
        let pieces = wrap(&signs, 37, 37);
        fits(&pieces, 37, 37);
        let glued: String = pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(glued, signs);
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
            let st = Style::new(false);
            let out = render(&p, Some(Tier::Privileged), st, width)
                + &explain(&p, st, width)
                + &note(st, &p.explanation, width)
                + "\n";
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
    fn display_escapes_control_bidi_and_invisible() {
        assert_eq!(display("ls \u{1b}[2K\u{202e}x"), "ls \\u{1b}[2K\\u{202e}x");
        assert_eq!(display("ls 'kéynote 2024.mov'"), "ls 'kéynote 2024.mov'");
        // Bidi controls, zero-width characters, the soft hyphen, fillers, a
        // tag character, a variation selector, the braille blank, an
        // annotation anchor, and the spaces that only look like a space.
        for c in [
            '\u{fe0f}',
            '\u{2800}',
            '\u{fff9}',
            '\u{061c}',
            '\u{200b}',
            '\u{200c}',
            '\u{200d}',
            '\u{2028}',
            '\u{2029}',
            '\u{2060}',
            '\u{2062}',
            '\u{feff}',
            '\u{00ad}',
            '\u{034f}',
            '\u{180e}',
            '\u{3164}',
            '\u{e0061}',
            '\u{00a0}',
            '\u{2000}',
            '\u{3000}',
            '\u{85}',
        ] {
            let shown = display(&format!("a{c}b"));
            assert!(!shown.contains(c), "{c:?} passed through");
            assert_eq!(shown, format!("a\\u{{{:x}}}b", c as u32));
        }
        // A combining mark is part of its letter: kept.
        assert_eq!(display("e\u{301}"), "e\u{301}");
    }

    #[test]
    fn prose_keeps_joiners_and_selectors_that_commands_escape() {
        let persian = "می\u{200c}خواهم";
        assert_eq!(prose(persian), persian);
        assert_eq!(display(persian), "می\\u{200c}خواهم");
        assert_eq!(prose("⚠\u{fe0f}"), "⚠\u{fe0f}");
        assert_eq!(display("ls /tmp/a\u{fe0f}b"), "ls /tmp/a\\u{fe0f}b");
        // Everything else hidden is still escaped in prose.
        assert_eq!(prose("a\u{200b}b\u{202e}c"), "a\\u{200b}b\\u{202e}c");
    }

    #[test]
    fn pasteable_keeps_line_breaks_and_says_when_it_escaped() {
        let script = "for f in *; do\n\techo \"$f\"\ndone";
        assert_eq!(pasteable(script), (script.to_owned(), false));
        assert_eq!(
            pasteable("ls \u{1b}[2K\n\u{200b}"),
            ("ls \\u{1b}[2K\n\\u{200b}".to_owned(), true)
        );
        assert_eq!(
            pasteable("ls /tmp/a\u{fe0f}b"),
            ("ls /tmp/a\\u{fe0f}b".to_owned(), true)
        );
    }

    #[test]
    fn a_multi_line_command_is_a_row_per_line_with_its_indent() {
        let cmd = |command: &str| Proposal {
            command: command.into(),
            ..proposal()
        };
        // One row per line, each ending in that line; the indent is kept,
        // the tab is shown, no line break is.
        let out = plain(&cmd("for f in *; do\n    echo \"$f\"\n\tdone\n"), None);
        let rows: Vec<&str> = out.lines().take(3).collect();
        assert!(rows[0].ends_with("for f in *; do"), "{out}");
        assert!(rows[1].ends_with("     echo \"$f\""), "{out}");
        assert!(rows[2].ends_with("\\u{9}done"), "{out}");
        assert!(!out.contains("\\u{a}"));
        // The later lines carry the break mark; the first does not, and nor
        // does a wrapped row's continuation.
        assert!(!rows[0].contains(BREAK) && rows[1].contains(BREAK) && rows[2].contains(BREAK));
        let long = format!("echo {}\nnext", "word ".repeat(30));
        let out = plain(&cmd(&long), None);
        let rows: Vec<&str> = out.lines().take_while(|l| !l.contains("risk")).collect();
        assert!(
            rows.len() > 2 && rows.iter().filter(|l| l.contains(BREAK)).count() == 1,
            "{out}"
        );
        assert!(rows.last().unwrap().ends_with("next"));
        // A trailing line break draws no empty row.
        assert_eq!(plain(&cmd("echo a\n"), None), plain(&cmd("echo a"), None));
        // A line that reads like the badge is marked as a line of the command.
        let out = plain(&cmd("rm -rf ~/work\n✓ read-only"), Some(Tier::Read));
        let alike: Vec<&str> = out.lines().filter(|l| l.ends_with("✓ read-only")).collect();
        assert_eq!(alike.len(), 2, "{out}");
        assert!(alike[0].contains(BREAK) && !alike[1].contains(BREAK));
    }

    #[test]
    fn notes_wrap_under_the_body_and_end_without_a_newline() {
        let st = Style::new(false);
        let said = "copied to the clipboard with pbcopy; no shell hook yet, so paste to run";
        let out = note(st, said, 40);
        assert!(!out.ends_with('\n'));
        for line in out.lines() {
            assert!(line.starts_with(INDENT) && cols(line) <= 40, "{line:?}");
        }
        assert_eq!(
            out.split('\n')
                .map(|l| l.trim())
                .collect::<Vec<_>>()
                .join(" "),
            said
        );
        assert_eq!(note(st, "refine: ", 80), "   refine: ");
    }
}
