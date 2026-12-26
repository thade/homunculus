//! Proposal in, decision out. No terminal code here.

use std::fmt::Write as _;
use std::io;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::model::{Proposal, Tier};
use crate::risk::Risk;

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
    /// Whether something has been typed that nothing has read. It stays there.
    fn typed_ahead(&mut self) -> io::Result<bool> {
        Ok(false)
    }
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
    /// Rows down, asked at each draw like the width. A command taller than
    /// the rows left beside the badge and the hints is folded by the menu,
    /// so its first line stays on screen.
    fn height(&self) -> usize {
        24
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
    /// for anything that writes or might.
    fn tier(self, tier: Tier, s: &str) -> String {
        match tier {
            Tier::Read => self.paint("32", s),
            Tier::Privileged => self.paint("31", s),
            Tier::WriteLocal | Tier::WriteWide => self.yellow(s),
        }
    }

    /// Takes the last `rows` rows back off the screen; nothing when off, as
    /// a dumb terminal could not.
    fn erase(self, rows: usize) -> String {
        if self.on {
            format!("\x1b[{rows}A\x1b[J")
        } else {
            String::new()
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

fn confirm_for(tier: Tier) -> Confirm {
    match tier {
        Tier::Read | Tier::WriteLocal => Confirm::Enter,
        Tier::WriteWide => Confirm::Y,
        Tier::Privileged => Confirm::TypedYes,
    }
}

/// The tier, how many lines the command has when that is worth saying, and
/// the first few reasons it is not read-only.
pub fn badge(risk: &Risk, lines: Option<usize>) -> String {
    badge_with(risk, &lines.map(length).unwrap_or_default(), 3)
}

fn length(lines: usize) -> String {
    format!(" · {lines} line{}", if lines == 1 { "" } else { "s" })
}

/// The tier, `length` after it, and at most `most` reasons.
fn badge_with(risk: &Risk, length: &str, most: usize) -> String {
    let mut s = label(risk.tier).to_owned() + length;
    if !risk.reasons.is_empty() {
        let shown: Vec<_> = risk.reasons.iter().take(most).map(|r| prose(r)).collect();
        s += &format!(": {}", shown.join("; "));
        if risk.reasons.len() > most {
            s += &format!("; and {} more", risk.reasons.len() - most);
        }
    }
    s
}

fn label(tier: Tier) -> &'static str {
    match tier {
        Tier::Read => "✓ read-only",
        Tier::WriteLocal => "⚠ writes under this directory",
        Tier::WriteWide => "⚠ write-wide",
        Tier::Privileged => "‼ privileged",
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
    for line in row_from(st, bar, (bar, room), text, room, paint) {
        out.push_str(&line);
        out.push('\n');
    }
}

/// `row`, with the first line after `head` and `first` columns wide, as the
/// lines it takes.
fn row_from(
    st: Style,
    bar: &str,
    (head, first): (&str, usize),
    text: &str,
    room: usize,
    paint: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let tail = format!("{bar}{}", " ".repeat(HANG));
    lines(
        st,
        text,
        (first, room.saturating_sub(HANG)),
        (head, &tail),
        paint,
    )
}

fn bar(tier: Tier, st: Style) -> String {
    format!(" {} ", st.tier(tier, "▌"))
}

/// What a command's lines are drawn as: a line each, except that a run of
/// blank lines is one item that says how many, so blank padding cannot push
/// the first line off the screen at the price of a byte a row. A single
/// blank line is still a line.
#[derive(Debug, PartialEq, Eq)]
enum Item<'a> {
    Line(&'a str),
    Blanks(usize),
}

impl Item<'_> {
    /// Lines of the command this stands for.
    fn lines(&self) -> usize {
        match self {
            Item::Line(_) => 1,
            Item::Blanks(n) => *n,
        }
    }
}

/// The command's lines as items. A line break at the very end is nothing to
/// draw.
fn items(command: &str) -> Vec<Item<'_>> {
    let mut items: Vec<Item> = Vec::new();
    for line in command.trim_end_matches('\n').split('\n') {
        match (line.is_empty(), items.last_mut()) {
            (true, Some(Item::Blanks(n))) => *n += 1,
            (true, Some(Item::Line(""))) => {
                items.pop();
                items.push(Item::Blanks(2));
            }
            _ => items.push(Item::Line(line)),
        }
    }
    items
}

/// Where to fold a command too tall for the rows it has: the rows kept at
/// the top, the rows kept at the bottom, and the lines of the command that
/// the fold hides. `groups` is the rows of each item with the lines the item
/// stands for; `avail` the rows the command may take, counting the one the
/// fold's own row needs. `None` when it fits, or when folding would show
/// no fewer rows.
fn fold(groups: &[(usize, Vec<String>)], avail: usize) -> Option<(usize, usize, usize)> {
    let total: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
    if total <= avail {
        return None;
    }
    // At least a row each side of the fold, whatever the height says.
    let budget = avail.saturating_sub(1).max(2);
    if total <= budget + 1 {
        return None;
    }
    // Row counts at which an item begins, so the fold falls between lines
    // where it can: the first line is the one that matters most, so the top
    // gets the larger half.
    let mut bounds = vec![0];
    for (_, rows) in groups {
        bounds.push(bounds.last().unwrap() + rows.len());
    }
    let at_most = |b: usize| bounds.iter().copied().filter(|&x| x <= b).max().unwrap();
    let from_end = |b: usize| {
        bounds
            .iter()
            .map(|&x| total - x)
            .filter(|&x| x <= b)
            .max()
            .unwrap()
    };
    let head_budget = budget - budget / 2;
    let mut head = at_most(head_budget);
    let mut tail = from_end(budget - head);
    head = at_most(budget - tail);
    // A line too tall to keep whole is cut mid-way rather than lost: its
    // first rows are still the first thing on screen.
    if head == 0 {
        head = head_budget;
        tail = from_end(budget - head);
    }
    if tail == 0 {
        tail = budget - head;
    }
    let hidden_rows = head..total - tail;
    let hidden_lines = groups
        .iter()
        .zip(bounds.windows(2))
        .filter(|(_, b)| b[0] < hidden_rows.end && b[1] > hidden_rows.start)
        .map(|((lines, _), _)| lines)
        .sum();
    Some((head, tail, hidden_lines))
}

/// The proposal itself: the command, the badge, a row per warning, and the
/// placeholders if any, each under the bar. Never folded, since there are no
/// keys here to unfold it; `height` is the terminal's, so the badge can say
/// to scroll up when the start has left the screen.
pub fn body(p: &Proposal, risk: &Risk, st: Style, width: usize, height: usize) -> String {
    let rows = height.saturating_sub(1);
    let (shown, folded) = body_within(p, risk, st, width, rows, false);
    if folded {
        body_within(p, risk, st, width, rows, true).0
    } else {
        shown
    }
}

/// `body` in at most `rows` rows where it can be: a command taller than the
/// rows left after the badge, the warnings and the placeholders keeps its
/// first and last lines, with one dim row between them that counts the
/// lines it hides, and the badge then says how many lines the command has.
/// So the first line, which is what a crafted command would push off the
/// screen, and the last, which is what the user has just read, are both in
/// view when the key is pressed. Also says whether it was folded: what the
/// fold hides may be the line that matters, so the menu runs nothing then.
///
/// If it is to be `whole` it is all there, however tall, with every reason. A
/// part of it is off the screen then, and the badge says where.
fn body_within(
    p: &Proposal,
    risk: &Risk,
    st: Style,
    width: usize,
    rows: usize,
    whole: bool,
) -> (String, bool) {
    let tier = risk.tier;
    let bar = bar(tier, st);
    let room = width.saturating_sub(GUTTER).max(1);
    // A command with line breaks is drawn as it would be typed, a row per
    // line with its indent kept, and every line after the first starts with
    // the break mark where a wrapped row is set in; a run of blank lines is
    // one marked row that counts them.
    let after_break = format!("{bar}{} ", st.dim(BREAK));
    let items = items(&p.command);
    let groups: Vec<(usize, Vec<String>)> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let head = if i == 0 {
                (bar.as_str(), room)
            } else {
                (after_break.as_str(), room.saturating_sub(HANG))
            };
            let rows = match item {
                Item::Line(line) => row_from(st, &bar, head, &display(line), room, &|t| st.bold(t)),
                Item::Blanks(n) => {
                    let text = format!("({n} blank lines)");
                    row_from(st, &bar, head, &text, room, &|t| st.dim(t))
                }
            };
            (item.lines(), rows)
        })
        .collect();
    let total_lines: usize = items.iter().map(Item::lines).sum();

    // The badge, the warnings and the placeholders: always whole, so the
    // command gets the rows they leave. The badge counts the lines when the
    // command is folded, and that can make it wrap, so the fold is decided
    // against the rows the counted badge takes.
    let rest = |badge: &str| {
        let mut s = String::new();
        row(&mut s, st, &bar, badge, room, &|t| st.tier(tier, t));
        // The model's warnings are safety notes: always on screen, not
        // behind `?`. They tend to be sentences, so each gets its own row
        // under the badge.
        for w in &p.warnings {
            let text = format!("⚠ {}", prose(w));
            row(&mut s, st, &bar, &text, room, &|t| st.yellow(t));
        }
        if !p.placeholders.is_empty() {
            let fill = format!("fill in: {}", prose(&p.placeholders.join(", ")));
            row(&mut s, st, &bar, &fill, room, &|t| st.dim(t));
        }
        s
    };
    let mut s = String::new();
    let all: Vec<&String> = groups.iter().flat_map(|(_, rows)| rows).collect();
    if whole {
        for line in &all {
            s.push_str(line);
            s.push('\n');
        }
        let mut length = length(total_lines);
        let end = rest(&badge_with(risk, &length, usize::MAX));
        if all.len() + end.lines().count() <= rows {
            return (s + &end, false);
        }
        length += ", scroll up for the first";
        return (s + &rest(&badge_with(risk, &length, usize::MAX)), false);
    }
    let plain = rest(&badge(risk, None));
    let counted = rest(&badge(risk, Some(total_lines)));
    let avail = |rest: &str| rows.saturating_sub(rest.lines().count());

    let fold = fold(&groups, avail(&plain)).and_then(|_| fold(&groups, avail(&counted)));
    match fold {
        None => {
            for line in all {
                s.push_str(line);
                s.push('\n');
            }
            s.push_str(&plain);
        }
        Some((head, tail, hidden)) => {
            for line in &all[..head] {
                s.push_str(line);
                s.push('\n');
            }
            let s_ = if hidden == 1 { "" } else { "s" };
            let text = format!("… {hidden} more line{s_} …");
            for line in row_from(
                st,
                &bar,
                (&after_break, room.saturating_sub(HANG)),
                &text,
                room,
                &|t| st.dim(t),
            ) {
                s.push_str(&line);
                s.push('\n');
            }
            for line in &all[all.len() - tail..] {
                s.push_str(line);
                s.push('\n');
            }
            s.push_str(&counted);
        }
    }
    (s, fold.is_some())
}

/// The key hints, which wrap between keys and never inside one, a line each
/// without the bar.
fn hints(
    p: &Proposal,
    tier: Tier,
    st: Style,
    room: usize,
    folded: bool,
    to_prompt: bool,
) -> Vec<String> {
    let gaps = !p.placeholders.is_empty();
    // In the order in which `decide` looks at them.
    let action = if gaps && !to_prompt {
        ("⏎", "fill in at prompt")
    } else if folded {
        ("⏎", "show all")
    } else if to_prompt {
        match (confirm_for(tier), gaps) {
            (Confirm::Enter, false) => ("⏎", "prompt"),
            (Confirm::Enter, true) => ("⏎", "fill in at prompt"),
            (Confirm::Y, false) => ("y", "prompt"),
            (Confirm::Y, true) => ("y", "fill in at prompt"),
            (Confirm::TypedYes, false) => ("y", "prompt (type yes)"),
            (Confirm::TypedYes, true) => ("y", "fill in at prompt (type yes)"),
        }
    } else {
        match confirm_for(tier) {
            Confirm::Enter => ("⏎", "run"),
            Confirm::Y => ("y", "run"),
            Confirm::TypedYes => ("y", "run (type yes)"),
        }
    };
    let mut all = vec![action, ("r", "refine"), ("?", "explain"), ("c", "copy")];
    if !to_prompt {
        all.push(("⇥", "prompt"));
    }
    all.push(("q", "quit"));
    key_lines(&all, st, room)
}

fn key_lines(hints: &[(&str, &str)], st: Style, room: usize) -> Vec<String> {
    let widths: Vec<usize> = hints.iter().map(|(k, l)| cols(k) + 1 + cols(l)).collect();
    pack(&widths, 2, room)
        .iter()
        .map(|line| {
            line.iter()
                .map(|&i| st.key(hints[i].0, hints[i].1))
                .collect::<Vec<_>>()
                .join("  ")
        })
        .collect()
}

/// The menu: the body, a blank row, and the key hints. The whole thing is
/// drawn in at most `height` rows where the body can be folded to make it
/// so, so the first line of the command is on screen beside the keys.
pub fn render(p: &Proposal, risk: &Risk, st: Style, width: usize, height: usize) -> String {
    draw(p, risk, st, width, height, false, false).0
}

/// `render`, and whether the command was folded. `whole` is all of it, however
/// tall.
fn draw(
    p: &Proposal,
    risk: &Risk,
    st: Style,
    width: usize,
    height: usize,
    whole: bool,
    to_prompt: bool,
) -> (String, bool) {
    let bar = bar(risk.tier, st);
    let room = width.saturating_sub(GUTTER).max(1);
    let hints = |folded| hints(p, risk.tier, st, room, folded, to_prompt);
    // Which hints there are depends on the fold, so it leaves room for either.
    let below = 1 + hints(false).len().max(hints(true).len());
    let rows = height.saturating_sub(below);
    let (mut s, folded) = body_within(p, risk, st, width, rows, whole);
    s.push_str(&bar);
    s.push('\n');
    for hint in hints(folded) {
        s.push_str(&bar);
        s.push_str(&hint);
        s.push('\n');
    }
    (s, folded)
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

/// A line that says the model is at work, for as long as this lives. A failed
/// write is ignored: the answer matters more than the line.
pub struct Thinking<'t> {
    t: &'t mut dyn Terminal,
    rows: usize,
}

impl<'t> Thinking<'t> {
    pub fn new(t: &'t mut dyn Terminal) -> Self {
        let mut line = Self { t, rows: 0 };
        line.show();
        line
    }

    pub fn show(&mut self) {
        let text = note(Style::new(self.t.colour()), "thinking…", self.t.width()) + "\n";
        self.rows = text.lines().count();
        let _ = self.t.write(&text);
    }

    /// Before anything else is written, or it would be taken for the line.
    pub fn hide(&mut self) {
        let _ = self.t.write(&Style::new(self.t.colour()).erase(self.rows));
    }
}

impl Drop for Thinking<'_> {
    fn drop(&mut self) {
        self.hide();
    }
}

/// What to do about a command that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remedy {
    /// Ask the model for another command.
    Fix,
    /// Put the command at the prompt, to be changed there.
    Prompt,
    Nothing,
}

/// Says how a command failed and asks what to do. If the user has typed on
/// already, that is the answer: they have moved on, and what they typed is
/// for the shell.
pub fn remedy(t: &mut dyn Terminal, how: &str) -> io::Result<Remedy> {
    if t.typed_ahead()? {
        return Ok(Remedy::Nothing);
    }
    let st = Style::new(t.colour());
    let width = t.width();
    let bar = bar(Tier::Privileged, st);
    let room = width.saturating_sub(GUTTER).max(1);
    let keys = [("f", "fix"), ("⇥", "prompt"), ("⏎", "dismiss")];
    let hints = key_lines(&keys, st, room);
    let mut s = fresh_line(st, width);
    row(&mut s, st, &bar, &format!("✗ {how}"), room, &|t| {
        st.tier(Tier::Privileged, t)
    });
    for hint in &hints {
        s += &format!("{bar}{hint}\n");
    }
    t.write(&s)?;
    let answer = loop {
        match t.key()? {
            Key::Char('f' | 'F') => break Remedy::Fix,
            Key::Tab => break Remedy::Prompt,
            Key::Enter | Key::Esc | Key::CtrlC | Key::Char('q' | 'Q') => break Remedy::Nothing,
            _ => {}
        }
    };
    if t.width() == width {
        t.write(&st.erase(hints.len()))?;
    }
    Ok(answer)
}

/// Goes to a new line if the output before did not end with one: the spaces
/// run over the edge then, and stay on the line otherwise.
fn fresh_line(st: Style, width: usize) -> String {
    if st.on {
        format!("{}\r\x1b[K", " ".repeat(width.saturating_sub(1)))
    } else {
        String::new()
    }
}

/// Show the proposal and wait for a decision. The key hints then go, since the
/// keys do nothing any more, unless something was written below them. A command
/// that had to be folded does not run from there: the run key draws all of it,
/// and pressed again it runs.
pub fn menu(t: &mut dyn Terminal, p: &Proposal, risk: &Risk) -> io::Result<Outcome> {
    menu_with(t, p, risk, false)
}

/// `confirm = "prompt"`: a harmless command goes straight to the prompt, shown
/// in full first and with any early keys thrown away so none can enter it
/// there; anything riskier asks before going to the prompt.
pub fn prompt(t: &mut dyn Terminal, p: &Proposal, risk: &Risk) -> io::Result<Outcome> {
    if confirm_for(risk.tier) == Confirm::Enter {
        t.discard_input()?;
        let st = Style::new(t.colour());
        t.write(&body(p, risk, st, t.width(), t.height()))?;
        return Ok(Outcome::Prompt(p.command.clone()));
    }
    menu_with(t, p, risk, true)
}

fn menu_with(
    t: &mut dyn Terminal,
    p: &Proposal,
    risk: &Risk,
    to_prompt: bool,
) -> io::Result<Outcome> {
    let st = Style::new(t.colour());
    let mut whole = false;
    loop {
        // The model call takes seconds; a key pressed during it answers
        // nothing. Nor does one pressed before all of the command was drawn.
        t.discard_input()?;
        let width = t.width();
        // The cursor is left on a row of its own, below the menu.
        let height = t.height().saturating_sub(1);
        let (text, folded) = draw(p, risk, st, width, height, whole, to_prompt);
        t.write(&text)?;
        let mut below = false;
        let outcome = decide(t, p, risk, st, folded, to_prompt, &mut below)?;
        // After a resize the terminal has wrapped the rows anew, and counting
        // them could take off part of the command.
        let countable = !below && t.width() == width;
        let Some(outcome) = outcome else {
            if countable {
                t.write(&st.erase(text.lines().count()))?;
            }
            whole = true;
            continue;
        };
        if countable {
            let room = width.saturating_sub(GUTTER).max(1);
            let hints = hints(p, risk.tier, st, room, folded, to_prompt);
            t.write(&st.erase(1 + hints.len()))?;
        }
        return Ok(outcome);
    }
}

/// Reads keys until one decides, ignoring those that mean nothing. `None` is
/// to show all of a command that is `folded`. `below` is set once anything has
/// been written under the menu.
fn decide(
    t: &mut dyn Terminal,
    p: &Proposal,
    risk: &Risk,
    st: Style,
    folded: bool,
    to_prompt: bool,
    below: &mut bool,
) -> io::Result<Option<Outcome>> {
    // A command with placeholders cannot run as-is: the run keys hand it to
    // the prompt instead, and the menu stays so ? and r still work.
    let fill = !p.placeholders.is_empty();
    let need = if fill && !to_prompt {
        Confirm::Enter
    } else {
        confirm_for(risk.tier)
    };
    let cmd = || p.command.clone();
    let accept = || {
        if fill || to_prompt {
            Outcome::Prompt(cmd())
        } else {
            Outcome::Run(cmd())
        }
    };
    let (needs_y, ask_yes, refused) = if to_prompt {
        (
            "this command needs y for the prompt",
            "type yes for the prompt: ",
            "not put at the prompt",
        )
    } else {
        (
            "this command needs y to run",
            "type yes to run: ",
            "not run",
        )
    };
    loop {
        // Caps lock or an emphatic Y should still work.
        let key = match t.key()? {
            Key::Char(c) => Key::Char(c.to_ascii_lowercase()),
            k => k,
        };
        match key {
            Key::Enter | Key::Char('y') if folded && (!fill || to_prompt) => return Ok(None),
            Key::Enter if need == Confirm::Enter => return Ok(Some(accept())),
            Key::Enter => say(t, st, needs_y)?,
            Key::Char('y') if need == Confirm::Y => return Ok(Some(accept())),
            Key::Char('y') if need == Confirm::TypedYes => {
                *below = true;
                match t.line(&note(st, ask_yes, t.width()))? {
                    Some(s) if s.trim() == "yes" => return Ok(Some(accept())),
                    _ => {
                        t.discard_input()?;
                        say(t, st, refused)?;
                    }
                }
            }
            Key::Char('y') => return Ok(Some(accept())),
            Key::Char('r') => {
                *below = true;
                match t.line(&note(st, "refine: ", t.width()))? {
                    Some(s) if !s.trim().is_empty() => {
                        return Ok(Some(Outcome::Refine(s.trim().to_owned())));
                    }
                    // Text pasted along with the `r` was meant for the line,
                    // and must not be read as menu keys now.
                    _ => t.discard_input()?,
                }
            }
            // The width is asked again: the menu may have sat open through a resize.
            Key::Char('?') => t.write(&explain(p, st, t.width()))?,
            Key::Char('c') => return Ok(Some(Outcome::Copy(cmd()))),
            Key::Tab if !to_prompt => return Ok(Some(Outcome::Prompt(cmd()))),
            Key::Char('q') | Key::Esc | Key::CtrlC => return Ok(Some(Outcome::Quit)),
            _ => continue,
        }
        *below = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scripted {
        ahead: bool,
        keys: Vec<Key>,
        lines: Vec<Option<String>>,
        /// Rows the terminal has; the menu folds a taller command to it.
        height: usize,
        colour: bool,
        /// Columns across, the last one for every later ask.
        widths: Vec<usize>,
        /// Everything the menu wrote.
        out: String,
        /// Pressed before the menu asked: read first unless discarded.
        early: Vec<Key>,
        /// Become `early` when a line is read.
        with_line: Vec<Key>,
    }

    impl Scripted {
        fn new(keys: &[Key], lines: &[Option<&str>]) -> Self {
            Self {
                ahead: false,
                keys: keys.iter().rev().copied().collect(),
                lines: lines.iter().rev().map(|l| l.map(str::to_owned)).collect(),
                height: 24,
                colour: false,
                widths: vec![80],
                out: String::new(),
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
        fn typed_ahead(&mut self) -> io::Result<bool> {
            Ok(self.ahead)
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
        fn write(&mut self, s: &str) -> io::Result<()> {
            self.out.push_str(s);
            Ok(())
        }
        fn height(&self) -> usize {
            self.height
        }
        fn colour(&self) -> bool {
            self.colour
        }
        fn width(&self) -> usize {
            // Narrower once the menu has been drawn.
            self.widths[usize::from(!self.out.is_empty()).min(self.widths.len() - 1)]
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

    fn wide() -> Risk {
        Tier::WriteWide.into()
    }

    /// The menu as text: no colour, a classic width, and rows enough that
    /// nothing is folded.
    fn plain(p: &Proposal, tier: Tier) -> String {
        render(p, &tier.into(), Style::new(false), 80, 200)
    }

    #[test]
    fn a_failure_is_fixed_edited_or_left() {
        for (keys, want) in [
            (&[Key::Char('x'), Key::Char('f')][..], Remedy::Fix),
            (&[Key::Tab], Remedy::Prompt),
            (&[Key::Enter], Remedy::Nothing),
            (&[Key::CtrlC], Remedy::Nothing),
        ] {
            let mut t = Scripted::new(keys, &[]);
            assert_eq!(remedy(&mut t, "exit 1").unwrap(), want);
            assert_eq!(t.out, " ▌ ✗ exit 1\n ▌ f fix  ⇥ prompt  ⏎ dismiss\n");
        }
        // Typed on: nothing is drawn, and no key is read.
        let mut t = Scripted::new(&[], &[]);
        t.ahead = true;
        assert_eq!(remedy(&mut t, "exit 1").unwrap(), Remedy::Nothing);
        assert_eq!(t.out, "");
        // The keys go once one is pressed; how it failed stays.
        let mut t = Scripted::new(&[Key::Enter], &[]);
        t.colour = true;
        remedy(&mut t, "exit 1").unwrap();
        assert!(t.out.ends_with("\n\x1b[1A\x1b[J"), "{:?}", t.out);
    }

    #[test]
    fn enter_runs_read_tier_only() {
        let mut t = Scripted::new(&[Key::Enter], &[]);
        assert_eq!(
            menu(&mut t, &proposal(), &Tier::Read.into()).unwrap(),
            Outcome::Run("rm -rf build".into())
        );

        // Anything more: Enter is refused, y runs.
        let mut t = Scripted::new(&[Key::Enter, Key::Char('y')], &[]);
        assert_eq!(
            menu(&mut t, &proposal(), &wide()).unwrap(),
            Outcome::Run("rm -rf build".into())
        );
    }

    #[test]
    fn the_keys_go_once_one_has_decided() {
        let erased = |keys: &[Key], colour, widths: &[usize]| {
            let mut t = Scripted::new(keys, &[]);
            t.colour = colour;
            t.widths = widths.to_vec();
            menu(&mut t, &proposal(), &Tier::Read.into()).unwrap();
            let at = t.out.find("\x1b[J")?;
            assert_eq!(at + 3, t.out.len(), "the last thing written");
            let rows = t.out[..at].rsplit("\x1b[").next()?.strip_suffix('A')?;
            Some(rows.parse::<usize>().unwrap())
        };
        // The blank row and the hints, however many rows those take.
        assert_eq!(erased(&[Key::Enter], true, &[80]), Some(2));
        assert_eq!(erased(&[Key::Char('q')], true, &[80]), Some(2));
        assert_eq!(erased(&[Key::Other, Key::Enter], true, &[30]), Some(3));
        // Not with something below them, on a resized or a plain terminal.
        assert_eq!(erased(&[Key::Char('?'), Key::Enter], true, &[80]), None);
        assert_eq!(erased(&[Key::Enter], true, &[80, 60]), None);
        assert_eq!(erased(&[Key::Enter], false, &[80]), None);
    }

    #[test]
    fn the_thinking_line_is_taken_back() {
        let mut t = Scripted::new(&[], &[]);
        t.colour = true;
        drop(Thinking::new(&mut t));
        assert!(t.out.contains("thinking…"));
        assert!(t.out.ends_with("\n\x1b[1A\x1b[J"), "{:?}", t.out);

        // Without escapes it stays, a line of its own.
        let mut t = Scripted::new(&[], &[]);
        drop(Thinking::new(&mut t));
        assert_eq!(t.out, "   thinking…\n");
    }

    #[test]
    fn keys_pressed_before_the_menu_asked_do_not_answer_it() {
        // While the model was thinking.
        let mut t = Scripted::new(&[Key::Char('q')], &[]);
        t.early = vec![Key::Char('y')];
        assert_eq!(menu(&mut t, &proposal(), &wide()).unwrap(), Outcome::Quit);

        // Pasted along with a key that then read an empty line.
        for (key, tier) in [('r', Tier::WriteWide), ('y', Tier::Privileged)] {
            let mut t = Scripted::new(&[Key::Char(key), Key::Char('q')], &[Some("")]);
            t.with_line = vec![Key::Char('c')];
            assert_eq!(
                menu(&mut t, &proposal(), &tier.into()).unwrap(),
                Outcome::Quit
            );
        }
    }

    #[test]
    fn privileged_needs_typed_yes() {
        let mut t = Scripted::new(
            &[Key::Char('y'), Key::Char('y'), Key::Char('q')],
            &[Some("no"), Some("yes")],
        );
        assert_eq!(
            menu(&mut t, &proposal(), &Tier::Privileged.into()).unwrap(),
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
            menu(&mut t, &proposal(), &wide()).unwrap(),
            Outcome::Refine("use trash".into())
        );

        // Empty refinement goes back to the menu.
        let mut t = Scripted::new(&[Key::Char('r'), Key::Char('c')], &[Some("")]);
        assert_eq!(
            menu(&mut t, &proposal(), &wide()).unwrap(),
            Outcome::Copy("rm -rf build".into())
        );

        let mut t = Scripted::new(&[Key::Tab], &[]);
        assert_eq!(
            menu(&mut t, &proposal(), &wide()).unwrap(),
            Outcome::Prompt("rm -rf build".into())
        );

        let mut t = Scripted::new(&[Key::Char('Y')], &[]);
        assert_eq!(
            menu(&mut t, &proposal(), &wide()).unwrap(),
            Outcome::Run("rm -rf build".into())
        );

        for k in [Key::Char('q'), Key::Char('Q'), Key::Esc, Key::CtrlC] {
            let mut t = Scripted::new(&[k], &[]);
            assert_eq!(menu(&mut t, &proposal(), &wide()).unwrap(), Outcome::Quit);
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
            menu(&mut t, &p, &wide()).unwrap(),
            Outcome::Prompt("ssh <user>@<host>".into())
        );

        let mut t = Scripted::new(&[Key::Char('r')], &[Some("the host is nas.local")]);
        assert_eq!(
            menu(&mut t, &p, &wide()).unwrap(),
            Outcome::Refine("the host is nas.local".into())
        );
    }

    // The safety text is checked for presence, never for layout.

    #[test]
    fn warnings_show_unasked_and_the_explanation_waits_for_a_key() {
        let out = plain(&proposal(), Tier::WriteWide);
        assert!(out.contains("destructive"));
        assert!(!out.contains("removes the build dir"));
        assert!(out.contains("write-wide"));
        assert!(explain(&proposal(), Style::new(false), 80).contains("removes the build dir"));
    }

    #[test]
    fn the_badge_says_why_escaped_and_briefly() {
        let risk = |reasons: &[&str]| Risk {
            tier: Tier::WriteWide,
            reasons: reasons.iter().map(|r| (*r).to_owned()).collect(),
        };
        let out = |r: &Risk| render(&proposal(), r, Style::new(false), 80, 200);
        assert!(
            out(&risk(&["deletes files", "writes `x`"]))
                .contains("write-wide: deletes files; writes `x`")
        );
        // The reasons quote the command, which the model wrote.
        let crafted = out(&risk(&["writes `a\x1b[2K\nb`"]));
        assert!(!crafted.contains('\x1b') && crafted.contains("\\u{1b}[2K"));
        let many = out(&risk(&["one", "two", "three", "four", "five"]));
        assert!(many.contains("three; and 2 more") && !many.contains("four"));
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
        assert_eq!(hint(Tier::Read), (true, false, false));
        assert_eq!(hint(Tier::WriteLocal), (true, false, false));
        assert_eq!(hint(Tier::WriteWide), (false, true, false));
        assert_eq!(hint(Tier::Privileged), (false, false, true));

        let p = Proposal {
            placeholders: vec!["host".into()],
            ..proposal()
        };
        let fill = plain(&p, Tier::Read);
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
        let out = plain(&p, Tier::WriteWide) + &explain(&p, Style::new(false), 80);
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
        let out = plain(&p, Tier::WriteWide) + &explain(&p, Style::new(false), 80);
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
            let out = render(&p, &Tier::Privileged.into(), st, width, 24)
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
        let out = plain(
            &cmd("for f in *; do\n    echo \"$f\"\n\tdone\n"),
            Tier::WriteWide,
        );
        let rows: Vec<&str> = out.lines().take(3).collect();
        assert!(rows[0].ends_with("for f in *; do"), "{out}");
        assert!(rows[1].ends_with("     echo \"$f\""), "{out}");
        assert!(rows[2].ends_with("\\u{9}done"), "{out}");
        assert!(!out.contains("\\u{a}"));
        // The later lines carry the break mark; the first does not, and nor
        // does a wrapped row's continuation.
        assert!(!rows[0].contains(BREAK) && rows[1].contains(BREAK) && rows[2].contains(BREAK));
        let long = format!("echo {}\nnext", "word ".repeat(30));
        let out = plain(&cmd(&long), Tier::WriteWide);
        let rows: Vec<&str> = out
            .lines()
            .take_while(|l| !l.contains("write-wide"))
            .collect();
        assert!(
            rows.len() > 2 && rows.iter().filter(|l| l.contains(BREAK)).count() == 1,
            "{out}"
        );
        assert!(rows.last().unwrap().ends_with("next"));
        // A trailing line break draws no empty row.
        assert_eq!(
            plain(&cmd("echo a\n"), Tier::WriteWide),
            plain(&cmd("echo a"), Tier::WriteWide)
        );
        // A line that reads like the badge is marked as a line of the command.
        let out = plain(&cmd("rm -rf ~/work\n✓ read-only"), Tier::Read);
        let alike: Vec<&str> = out.lines().filter(|l| l.ends_with("✓ read-only")).collect();
        assert_eq!(alike.len(), 2, "{out}");
        assert!(alike[0].contains(BREAK) && !alike[1].contains(BREAK));
    }

    /// A command of `n` lines, the first and last of them telling.
    fn tall(n: usize) -> Proposal {
        let mut lines = vec!["rm -rf ~/work".to_owned()];
        lines.extend((2..n).map(|i| format!("echo step {i}")));
        lines.push("echo done".to_owned());
        Proposal {
            command: lines.join("\n"),
            ..proposal()
        }
    }

    /// The command rows of a rendering: everything before the badge.
    fn command_rows(out: &str) -> Vec<&str> {
        out.lines()
            .take_while(|l| !l.contains("write-wide"))
            .collect()
    }

    #[test]
    fn a_run_of_blank_lines_is_one_counted_row() {
        let cmd = |command: &str| Proposal {
            command: command.into(),
            ..proposal()
        };
        // Two or more blank lines fold to one dim row that counts them, set
        // in like any later line; the lines around it are untouched.
        let out = plain(&cmd("echo a\n\n\n\necho b"), Tier::WriteWide);
        let rows = command_rows(&out);
        assert_eq!(rows.len(), 3, "{out}");
        assert!(rows[0].ends_with("echo a"));
        assert!(rows[1].contains(BREAK) && rows[1].ends_with("(3 blank lines)"));
        assert!(rows[2].contains(BREAK) && rows[2].ends_with("echo b"));
        // A single blank line is still its own marked, empty row.
        let out = plain(&cmd("echo a\n\necho b"), Tier::WriteWide);
        let rows = command_rows(&out);
        assert_eq!(rows.len(), 3, "{out}");
        assert!(rows[1].trim_end().ends_with(BREAK) && !out.contains("blank"));
        // Blank padding at the top is counted too, as the first row.
        let out = plain(&cmd("\n\necho a"), Tier::WriteWide);
        let rows = command_rows(&out);
        assert!(rows[0].ends_with("(2 blank lines)") && !rows[0].contains(BREAK));
        assert!(rows[1].ends_with("echo a"));
        // What is pasted or printed is the command as written.
        let padded = "echo a\n\n\n\necho b";
        assert_eq!(pasteable(padded), (padded.to_owned(), false));
        assert_eq!(
            items(padded),
            [Item::Line("echo a"), Item::Blanks(3), Item::Line("echo b")]
        );
        assert_eq!(
            items("a\n\nb\n"),
            [Item::Line("a"), Item::Line(""), Item::Line("b")]
        );
    }

    #[test]
    fn a_tall_command_keeps_its_first_and_last_lines_in_view() {
        let st = Style::new(false);
        let p = tall(30);
        let out = render(&p, &wide(), st, 80, 12);
        assert!(out.lines().count() <= 12, "{out}");
        let rows = command_rows(&out);
        assert!(rows[0].ends_with("rm -rf ~/work"), "{out}");
        assert!(rows.last().unwrap().ends_with("echo done"), "{out}");
        // One dim counted row stands for the hidden lines, and the badge
        // says how long the command really is.
        let folds: Vec<&&str> = rows.iter().filter(|l| l.contains("more lines")).collect();
        assert_eq!(folds.len(), 1, "{out}");
        assert!(folds[0].contains(BREAK));
        let shown = rows.len() - 1;
        assert!(
            folds[0].ends_with(&format!("… {} more lines …", 30 - shown)),
            "{out}"
        );
        assert!(out.contains("write-wide · 30 lines"), "{out}");
        // The rows kept on either side are whole lines, each still marked.
        assert!(rows[1..].iter().all(|l| l.contains(BREAK)), "{out}");
        // The badge, the warning and the keys are all still there.
        assert!(out.contains("destructive") && out.contains("⏎ show all"));

        // The same at the width of a phone: the hints take more rows, the
        // command gets fewer, the counted badge wraps like any row, and the
        // whole thing still fits.
        let out = render(&p, &wide(), st, 40, 16);
        assert!(out.lines().count() <= 16, "{out}");
        assert!(out.lines().next().unwrap().ends_with("rm -rf ~/work"));
        assert!(out.contains("more lines") && out.contains("· 30"), "{out}");

        // Blank padding is collapsed before anything is folded, and when the
        // fold does hide a run its lines count as what they are: 35 lines,
        // the first and last kept, the run and three others hidden.
        let padded = Proposal {
            command: format!(
                "rm -rf ~/work{}echo a\necho b\necho c\necho hello",
                "\n".repeat(31)
            ),
            ..proposal()
        };
        let out = render(&padded, &wide(), st, 80, 200);
        assert!(out.contains("(30 blank lines)") && !out.contains("more line"));
        assert_eq!(command_rows(&out).len(), 6);
        let out = render(&padded, &wide(), st, 80, 7);
        assert!(out.lines().count() <= 7, "{out}");
        assert!(
            out.contains("… 33 more lines …") && out.contains("· 35 lines"),
            "{out}"
        );
        assert!(out.lines().next().unwrap().ends_with("rm -rf ~/work"));
        assert!(command_rows(&out).last().unwrap().ends_with("echo hello"));

        // A single line too tall to keep whole is cut, not dropped.
        let one = Proposal {
            command: format!("echo {}end", "word ".repeat(200)),
            ..proposal()
        };
        let out = render(&one, &wide(), st, 80, 12);
        assert!(out.lines().count() <= 12, "{out}");
        let first = out.lines().next().unwrap();
        assert!(
            first.contains("echo word") && first.ends_with(" word"),
            "{out}"
        );
        assert!(
            out.contains("… 1 more line …") && out.contains("· 1 line\n"),
            "{out}"
        );
        assert!(command_rows(&out).last().unwrap().ends_with("end"));
    }

    #[test]
    fn nothing_is_folded_when_the_command_fits() {
        let st = Style::new(false);
        // 30 command rows, the badge, the warning, a blank row and the hints
        // make 34: that height shows every line.
        let p = tall(30);
        let out = render(&p, &wide(), st, 80, 34);
        assert_eq!(out.lines().count(), 34, "{out}");
        assert_eq!(command_rows(&out).len(), 30);
        assert!(
            !out.contains("more line") && !out.contains("30 lines"),
            "{out}"
        );
        assert_eq!(out, render(&p, &wide(), st, 80, 200));
        // One row short, and it folds.
        let out = render(&p, &wide(), st, 80, 33);
        assert!(
            out.lines().count() <= 33 && out.contains("more lines"),
            "{out}"
        );

        // The menu folds to the terminal's own height.
        let mut t = Scripted::new(&[Key::Char('q')], &[]);
        t.height = 10;
        assert_eq!(menu(&mut t, &p, &wide()).unwrap(), Outcome::Quit);
        assert!(t.out.contains("more lines") && t.out.lines().count() <= 10);
        let mut t = Scripted::new(&[Key::Char('q')], &[]);
        t.height = 40;
        menu(&mut t, &p, &wide()).unwrap();
        assert!(!t.out.contains("more lines"));
    }

    #[test]
    fn a_folded_command_runs_only_once_all_of_it_was_shown() {
        // The line that matters is in the middle, and its reason is the last.
        let mut p = tall(30);
        p.command = p.command.replace("echo step 15", "rm -r ~/HIDDEN");
        let reasons: Vec<String> = (1..=5).map(|i| format!("reason {i}")).collect();
        let run = Outcome::Run(p.command.clone());
        let hidden = |s: &str| !s.contains("HIDDEN") && !s.contains("reason 5");
        for (tier, keys, lines) in [
            (Tier::Read, &[Key::Enter, Key::Enter][..], &[][..]),
            (Tier::Read, &[Key::Char('y'), Key::Enter], &[]),
            (Tier::WriteWide, &[Key::Char('y'), Key::Char('y')], &[]),
            // Enter shows it, and is still not enough to run it.
            (
                Tier::WriteWide,
                &[Key::Enter, Key::Enter, Key::Char('y')],
                &[],
            ),
            (
                Tier::Privileged,
                &[Key::Char('y'), Key::Char('y')],
                &[Some("yes")],
            ),
        ] {
            let risk = Risk {
                tier,
                reasons: reasons.clone(),
            };
            let mut t = Scripted::new(keys, lines);
            t.height = 12;
            assert_eq!(menu(&mut t, &p, &risk).unwrap(), run);
            assert!(t.keys.is_empty() && t.lines.is_empty());
            let (folded, all) = t.out.split_once("show all").unwrap();
            assert!(folded.contains("more lines") && hidden(folded), "{folded}");
            for line in p.command.lines() {
                assert!(all.contains(line), "{line} is not in\n{all}");
            }
            assert!(all.contains("reason 5"));
            assert!(all.contains("30 lines, scroll up for the first"), "{all}");
            assert!(!all.contains("more line") && !all.contains("show all"));
        }
        // Folded, it can be left, copied, or put at the prompt.
        for (key, want) in [
            (Key::Char('q'), Outcome::Quit),
            (Key::Char('c'), Outcome::Copy(p.command.clone())),
            (Key::Tab, Outcome::Prompt(p.command.clone())),
        ] {
            let mut t = Scripted::new(&[key], &[]);
            t.height = 12;
            assert_eq!(menu(&mut t, &p, &wide()).unwrap(), want);
            assert!(hidden(&t.out));
        }
        // With a gap to fill in it goes to the prompt, and does not run.
        p.placeholders.push("dir".into());
        let mut t = Scripted::new(&[Key::Enter], &[]);
        t.height = 12;
        let want = Outcome::Prompt(p.command.clone());
        assert_eq!(menu(&mut t, &p, &wide()).unwrap(), want);
        assert!(!t.out.contains("show all"));
    }

    #[test]
    fn all_of_a_command_takes_the_place_of_the_fold() {
        let p = tall(30);
        let menu_of = |keys: &[Key], widths: &[usize]| {
            let mut t = Scripted::new(keys, &[]);
            (t.height, t.colour, t.widths) = (12, true, widths.to_vec());
            menu(&mut t, &p, &wide()).unwrap();
            t.out
        };
        let (y, q) = (Key::Char('y'), Key::Char('q'));
        // The fold is as tall as the terminal, less the row for the cursor:
        // that one would push the first line off the screen.
        let folded = render(&p, &wide(), Style::new(true), 80, 11);
        assert_eq!(folded.lines().count(), 11);
        let erase = format!("\x1b[{}A\x1b[J", folded.lines().count());
        assert!(menu_of(&[y, q], &[80]).starts_with(&(folded.clone() + &erase)));
        // Not if something was written below, or the rows have moved.
        assert!(!menu_of(&[Key::Char('?'), y, q], &[80]).contains(&erase));
        assert!(!menu_of(&[y, q], &[80, 60]).contains(&erase));
        // With room for it by then, there is nowhere to scroll.
        let (all, _) = draw(&p, &wide(), Style::new(false), 80, 34, true, false);
        assert_eq!(all.lines().count(), 34);
        assert!(all.contains("30 lines") && !all.contains("scroll"));
        // A key pressed too early does not run it.
        let mut t = Scripted::new(&[y, q], &[]);
        t.height = 12;
        t.early = vec![y, y];
        assert_eq!(menu(&mut t, &p, &wide()).unwrap(), Outcome::Quit);
    }

    #[test]
    fn prompt_mode_shows_harmless_commands_whole_and_asks_for_riskier_ones() {
        // A tall read-only command goes straight to the prompt, never folded,
        // and any key pressed while thinking is thrown away.
        let mut p = tall(30);
        p.command = p.command.replace("echo step 15", "echo MIDDLE_LINE");
        let mut t = Scripted::new(&[], &[]);
        t.height = 10;
        t.early = vec![Key::Enter];
        assert_eq!(
            prompt(&mut t, &p, &Tier::Read.into()).unwrap(),
            Outcome::Prompt(p.command.clone())
        );
        assert!(t.early.is_empty(), "early keys are discarded");
        assert!(t.out.contains("MIDDLE_LINE") && !t.out.contains("more lines"));
        assert!(t.out.contains("30 lines, scroll up for the first"));

        // Short read-only commands keep the plain badge.
        let short = Proposal {
            command: "ls -la".into(),
            warnings: vec![],
            ..proposal()
        };
        let mut t = Scripted::new(&[], &[]);
        assert_eq!(
            prompt(&mut t, &short, &Tier::Read.into()).unwrap(),
            Outcome::Prompt("ls -la".into())
        );
        assert!(t.out.contains("✓ read-only\n") && !t.out.contains("1 line"));

        // Write-wide and privileged commands still ask, unfold first if tall,
        // cannot be bypassed with Tab, and hand to the prompt once confirmed.
        let mut t = Scripted::new(&[Key::Tab, Key::Enter, Key::Char('y'), Key::Char('y')], &[]);
        t.height = 12;
        assert_eq!(
            prompt(&mut t, &p, &wide()).unwrap(),
            Outcome::Prompt(p.command.clone())
        );
        assert!(t.out.contains("show all") && t.out.contains("MIDDLE_LINE"));
        assert!(t.out.contains("y prompt") && !t.out.contains("⇥ prompt"));

        let mut t = Scripted::new(
            &[Key::Enter, Key::Char('y'), Key::Char('y')],
            &[Some("no"), Some("yes")],
        );
        assert_eq!(
            prompt(&mut t, &proposal(), &Tier::Privileged.into()).unwrap(),
            Outcome::Prompt("rm -rf build".into())
        );
        assert!(t.out.contains("needs y for the prompt"));
        assert!(t.out.contains("not put at the prompt"));
    }

    #[test]
    fn prompt_mode_names_the_key_that_a_gap_needs() {
        let mut p = Proposal {
            command: "kill <pid>".into(),
            placeholders: vec!["<pid>".into()],
            ..proposal()
        };
        let drawn = |p: &Proposal, risk: &Risk, height, keys: &[Key], lines: &[Option<&str>]| {
            let mut t = Scripted::new(keys, lines);
            t.height = height;
            let outcome = prompt(&mut t, p, risk).unwrap();
            assert_eq!(outcome, Outcome::Prompt(p.command.clone()));
            t.out
        };
        let y = Key::Char('y');
        let out = drawn(&p, &wide(), 24, &[y], &[]);
        assert!(out.contains("y fill in at prompt") && !out.contains("⏎"));
        let out = drawn(&p, &Tier::Privileged.into(), 24, &[y], &[Some("yes")]);
        assert!(out.contains("y fill in at prompt (type yes)"));
        // A tall one is shown whole first, and says so.
        p.command = format!("{}\nkill <pid>", tall(30).command);
        let out = drawn(&p, &wide(), 12, &[Key::Enter, y], &[]);
        let (first, then) = out.split_once("⏎ show all").unwrap();
        assert!(!first.contains("fill in at prompt"));
        assert!(then.contains("y fill in at prompt"));
    }

    #[test]
    fn every_rendered_line_fits_the_height() {
        let st = Style::new(false);
        let p = Proposal {
            warnings: vec!["a".into(), "b".into()],
            placeholders: vec!["user".into()],
            ..tall(40)
        };
        // Below a row each side of the fold the menu overflows by design, so
        // the heights leave at least three rows for the command.
        for width in [32, 48, 80] {
            for height in [12, 16, 24, 40] {
                let out = render(&p, &Tier::Privileged.into(), st, width, height);
                let rows = out.lines().count();
                assert!(rows <= height, "{width}x{height}: {rows} rows\n{out}");
                assert!(out.lines().next().unwrap().ends_with("rm -rf ~/work"));
                assert!(command_rows_of(&out).last().unwrap().ends_with("echo done"));
            }
        }
    }

    /// `command_rows` for another badge.
    fn command_rows_of(out: &str) -> Vec<&str> {
        out.lines()
            .take_while(|l| !l.contains("privileged"))
            .collect()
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
