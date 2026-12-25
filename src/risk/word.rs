//! One word of a command as the program will get it, as far as that can be
//! told without running anything.

use std::ops::Range;

use tree_sitter::Node;

/// Stands for text only known when the command runs.
const UNKNOWN: char = '\u{FFFC}';

#[derive(Debug, Clone, Default)]
pub struct Word {
    /// Quotes and escapes resolved, `~` for the home folder, and `UNKNOWN`
    /// for each part that is not known.
    pub text: String,
    /// Can become several words: an unquoted variable, a glob, `{a,b}`.
    pub splits: bool,
}

impl Word {
    pub fn read(n: Node, src: &str) -> Self {
        let mut w = Self::default();
        w.push(n, src, false);
        w
    }

    /// Any number of words, from a list only known when the command runs.
    pub fn several() -> Self {
        Self {
            text: UNKNOWN.into(),
            splits: true,
        }
    }

    /// This word once a program puts a name in place of each `gap` in it. The
    /// name is unknown, but for starting with `prefix`.
    pub fn filled(&self, gap: &str, prefix: &str) -> Self {
        let text = if self.text.contains(UNKNOWN) {
            // The rest of the gap could be in the unknown part.
            UNKNOWN.into()
        } else {
            self.text.replace(gap, &format!("{prefix}{UNKNOWN}"))
        };
        Self {
            text,
            splits: self.splits,
        }
    }

    /// The word, if it is always exactly this.
    pub fn fixed(&self) -> Option<&str> {
        (!self.splits && !self.text.contains(UNKNOWN)).then_some(&self.text)
    }

    /// The text up to the first part that is not known.
    pub fn known_start(&self) -> &str {
        self.text.split(UNKNOWN).next().unwrap_or_default()
    }

    pub fn is_flag(&self) -> bool {
        self.text.starts_with('-') && self.text.len() > 1
    }

    /// Not a flag as written, but the program may be handed one: a file
    /// called `-delete`, or a variable that holds it.
    pub fn may_be_flag(&self) -> bool {
        self.splits || self.text.starts_with(UNKNOWN)
    }

    /// What a recursive delete of this would take with it, when that is a
    /// place nobody means: `/`, a top-level folder, the home folder, or
    /// `"$dir"/*` with `dir` empty.
    pub fn vital(&self) -> Option<String> {
        // `{/usr,/etc}` is each of them.
        if self.splits
            && let Some((before, rest)) = self.text.split_once('{')
            && let Some((list, after)) = rest.split_once('}')
            && !after.contains('{')
        {
            return list.split(',').find_map(|item| {
                Self {
                    text: format!("{before}{item}{after}"),
                    splits: false,
                }
                .vital()
            });
        }
        let mut t = self.text.as_str();
        while let Some(s) = ["/*", "/.*", "/.", "/"]
            .iter()
            .find_map(|e| t.strip_suffix(e))
        {
            t = s;
        }
        if t == "~" {
            return Some("your home folder".into());
        }
        if t == ".." {
            return Some("the parent folder".into());
        }
        if t.is_empty() && !self.text.is_empty() {
            return Some("/".into());
        }
        if t.chars().all(|c| c == UNKNOWN) && t.len() < self.text.len() {
            return Some("/ if its variable is empty".into());
        }
        let parts: Vec<_> = t.strip_prefix('/')?.split('/').collect();
        match parts[..] {
            ["tmp"] => None,
            [_] | ["Users" | "home", _] => Some(t.replace(UNKNOWN, "…")),
            _ => None,
        }
    }

    fn unknown(&mut self, splits: bool) {
        self.text.push(UNKNOWN);
        self.splits |= splits;
    }

    fn push(&mut self, n: Node, src: &str, quoted: bool) {
        let text = &src[n.byte_range()];
        let kids = || (0..n.child_count()).filter_map(|i| n.child(i));
        match n.kind() {
            "command_name" => kids().for_each(|c| self.push(c, src, quoted)),
            "concatenation" => {
                let mut at = n.start_byte();
                for c in kids() {
                    self.unquoted(src, at..c.start_byte());
                    self.push(c, src, quoted);
                    at = c.end_byte();
                }
                self.unquoted(src, at..n.end_byte());
            }
            "word" | "number" if n.child_count() == 0 => self.unquoted(src, n.byte_range()),
            "raw_string" => self.text.push_str(text.trim_matches('\'')),
            "ansi_c_string" if !text.contains('\\') => {
                self.text
                    .push_str(text.trim_start_matches('$').trim_matches('\''));
            }
            "ansi_c_string" => self.unknown(false),
            "string" => {
                // The parser leaves some of the text between the parts out
                // of the tree, so it is read from the source.
                let mut at = n.start_byte() + 1;
                let end = n.end_byte().saturating_sub(1).max(at);
                for c in kids().filter(Node::is_named) {
                    if c.kind() != "string_content" {
                        self.quoted(&src[at..c.start_byte().max(at)]);
                        self.push(c, src, true);
                        at = c.end_byte();
                    }
                }
                self.quoted(&src[at.min(end)..end]);
            }
            "simple_expansion" | "expansion" => {
                match text.trim_matches(|c| "${}".contains(c)) {
                    // Never empty and never a flag.
                    "HOME" => self.text.push('~'),
                    // But a folder may be called `x -delete`.
                    "PWD" => {
                        self.text.push('.');
                        self.splits |= !quoted;
                    }
                    // `"$@"` and `"${x[@]}"` are a word for each item, quoted
                    // or not, and `"${x:-$@}"` is too.
                    _ if text.contains('@') => self.unknown(true),
                    _ => self.unknown(!quoted && !is_number(text)),
                }
            }
            "command_substitution" | "arithmetic_expansion" => self.unknown(!quoted),
            // A path, /dev/fd/63.
            "process_substitution" => {
                self.text.push_str("/dev/fd/");
                self.unknown(false);
            }
            _ => self.unknown(true),
        }
    }

    fn unquoted(&mut self, src: &str, part: Range<usize>) {
        // The parser may cut a word in two between `{` and `}`.
        let closes = src[part.end..].starts_with('}');
        let s = &src[part];
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('\n') | None => {}
                    Some(c) => self.text.push(c),
                },
                '*' | '?' | '[' => {
                    self.splits = true;
                    self.text.push(c);
                }
                // `{}` is text, but `a{},b}` is `a}` and `ab`.
                '{' if !chars.peek().map_or(closes, |c| *c == '}') => {
                    self.splits = true;
                    self.text.push(c);
                }
                ',' if self.text.contains('{') => {
                    self.splits = true;
                    self.text.push(c);
                }
                '.' if self.text.contains('{') && self.text.ends_with('.') => {
                    self.splits = true;
                    self.text.push(c);
                }
                c => self.text.push(c),
            }
        }
    }

    fn quoted(&mut self, s: &str) {
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('\n') | None => {}
                    Some(c) if "$`\"\\".contains(c) => self.text.push(c),
                    Some(c) => self.text.extend(['\\', c]),
                },
                c => self.text.push(c),
            }
        }
    }
}

/// `$?`, `${#x}` and the like, which are never more than digits.
fn is_number(expansion: &str) -> bool {
    matches!(expansion, "$?" | "$#" | "$$" | "$!")
        || expansion
            .strip_prefix("${#")
            .and_then(|s| s.strip_suffix('}'))
            .is_some_and(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}
