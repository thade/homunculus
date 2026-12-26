//! The aliases and functions of the user's own shell, as the hook sends them.
//! A command that is entered there runs these and not what the name means to
//! bash. An alias can have a secret in it, so what one stands for is not shown,
//! sent or written down: only its name is.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::os::fd::{FromRawFd, RawFd};

use crate::model::Tier;
use crate::risk::{self, Risk};

#[derive(Debug, Default)]
pub struct Names {
    aliases: HashMap<String, String>,
    /// Of zsh: they count anywhere on the line.
    global: HashSet<String>,
    /// Of zsh: `txt` for `notes.txt` as a command.
    suffix: HashSet<String>,
    functions: HashSet<String>,
}

/// Functions that stand in for `cd` with something added, as version managers
/// have them. They run whenever the user goes anywhere, hm or not.
const GOES_TO: &[&str] = &["cd", "pushd", "popd"];

/// What the parser does not take for the name of a command, though it can be
/// that of an alias.
#[rustfmt::skip]
const KEYWORDS: &[&str] = &[
    "export", "declare", "typeset", "readonly", "local", "unset", "[", "[[", "if", "for", "while",
    "until", "case", "select", "function", "time", "!", "{",
];

/// Past this an alias is not one that somebody wrote to be read.
const LONGEST: usize = 10_000;

impl Names {
    /// `None` if there is no hook, or one from before it sent these.
    pub fn from_env() -> Option<Self> {
        let fd: RawFd = std::env::var("HM_NAMES_FD").ok()?.parse().ok()?;
        if fd < 3 {
            return None;
        }
        // SAFETY: as in `Hook::from_env`.
        let mut from = unsafe {
            if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) == -1 {
                return None;
            }
            File::from_raw_fd(fd)
        };
        let mut sent = vec![];
        from.read_to_end(&mut sent).ok()?;
        Self::read(&String::from_utf8_lossy(&sent))
    }

    /// Entries end with a NUL and start with a letter for what they are. zsh
    /// has one for each name, and bash two lists as it prints them. The last
    /// is `.`: without it the shell did not get to the end.
    fn read(sent: &str) -> Option<Self> {
        let mut names = Self::default();
        for entry in sent.split_terminator('\0') {
            let mut chars = entry.chars();
            let kind = chars.next()?;
            let rest = chars.as_str();
            let (name, value) = rest.split_once('=').unwrap_or((rest, ""));
            match kind {
                'a' => drop(names.aliases.insert(name.into(), value.into())),
                'g' => drop(names.global.insert(name.into())),
                's' => drop(names.suffix.insert(name.into())),
                'f' => drop(names.functions.insert(rest.into())),
                'F' => names.functions.extend(rest.lines().map(str::to_owned)),
                'A' => names.aliases.extend(listed(rest)),
                '.' => return Some(names),
                _ => {}
            }
        }
        None
    }

    /// Whether the user's shell has a command of this name of its own.
    pub fn has(&self, name: &str) -> bool {
        let suffix = || Some(name.rsplit_once('.')?.1);
        self.aliases.contains_key(name)
            || self.functions.contains(name)
            || suffix().is_some_and(|s| self.suffix.contains(s))
    }

    /// Those that a request has in it as a word.
    pub fn named_in(&self, request: &str) -> Vec<String> {
        let mut found: Vec<String> = vec![];
        for word in request.split_whitespace() {
            let around = |c: char| "'\"`,;:?!()".contains(c);
            let word = word.trim_matches(around);
            // `..` can be one, and `gst.` ends a sentence.
            let ended = word.trim_end_matches(|c| c == '.' || around(c));
            let known = |w: &&str| self.aliases.contains_key(*w) || self.functions.contains(*w);
            if let Some(name) = [word, ended].into_iter().find(known)
                && !found.iter().any(|w| w == name)
            {
                found.push(name.to_owned());
            }
        }
        found
    }

    /// The risk of a line in the user's shell, given what it is without these.
    /// Also the line with its aliases written out, if it has any. With `gaps`
    /// the first was found with more in view than the line, so it only rises.
    pub fn rate(&self, plain: Risk, line: &str, gaps: bool) -> (Risk, Option<String>) {
        let mut risk = plain;
        let Some((full, mut own)) = self.expand(line) else {
            risk.raise(
                Tier::WriteWide,
                "uses an alias of yours that hm cannot follow",
            );
            return (risk, None);
        };
        let mut real = risk::assess(&full);
        for name in risk::called(&full).unwrap_or_default() {
            if let Some(name) = name.name.filter(|n| self.functions.contains(n))
                && !GOES_TO.contains(&name.as_str())
            {
                real.raise(Tier::WriteWide, "");
                own.push((name, "function"));
            }
        }
        if own.is_empty() {
            return (risk, None);
        }
        let why = |(name, kind): &(String, &str)| format!("runs your {kind} `{name}`");
        // `real` may quote what an alias stands for, so its reasons stay here.
        if real.tier > risk.tier || (real.tier < risk.tier && !gaps) {
            risk = real.tier.into();
            for name in &own {
                risk.raise(real.tier, why(name));
            }
        } else {
            for name in &own {
                let unknown = format!("hm does not know `{}`", name.0);
                for reason in risk.reasons.iter_mut().filter(|r| **r == unknown) {
                    *reason = why(name);
                }
            }
        }
        (risk, Some(full))
    }

    /// The line as the shell will have it, and the aliases that are in it.
    /// `None` if hm cannot tell.
    fn expand(&self, line: &str) -> Option<(String, Vec<(String, &'static str)>)> {
        let ends = |c: char| c.is_whitespace() || ";|&()<>".contains(c);
        let mut words = line.split(ends);
        if words.any(|w| {
            self.global.contains(w) || (KEYWORDS.contains(&w) && self.aliases.contains_key(w))
        }) {
            return None;
        }
        let mut ran = vec![];
        let full = self.written_out(line, &mut vec![], &mut ran)?;
        if ran.is_empty() && !full.contains("eval") {
            return Some((full, vec![]));
        }
        let left = risk::called(&full)?;
        for call in &left {
            // Code in a string has names of its own.
            if call.name.as_deref() == Some("eval") {
                let part = |c: char| !(c.is_alphanumeric() || "_-.".contains(c));
                if full.split(part).any(|w| self.has(w)) {
                    return None;
                }
            }
            // `alias t=time; t ls` has one more to go.
            let raw = &full[call.at.clone()];
            if call.alias && self.aliases.contains_key(raw) && !ran.iter().any(|r| r == raw) {
                return None;
            }
        }
        Some((full, ran.into_iter().map(|r| (r, "alias")).collect()))
    }

    /// `inside` are the aliases that this is a part of: none is looked up
    /// again in its own text.
    fn written_out(
        &self,
        line: &str,
        inside: &mut Vec<String>,
        ran: &mut Vec<String>,
    ) -> Option<String> {
        let mut out = String::new();
        let mut at = 0;
        for call in risk::called(line)? {
            let mut words = std::iter::once(&call.at).chain(&call.args);
            while let Some(word) = words.next().filter(|w| call.alias && w.start >= at) {
                let name = &line[word.clone()];
                let Some(value) = self.aliases.get(name) else {
                    break;
                };
                if inside.iter().any(|i| i == name) {
                    break;
                }
                if ran.len() > 100 {
                    return None;
                }
                if !ran.iter().any(|r| r == name) {
                    ran.push(name.to_owned());
                }
                inside.push(name.to_owned());
                let value = self.written_out(value, inside, ran)?;
                inside.pop();
                out.push_str(&line[at..word.start]);
                out.push_str(&value);
                at = word.end;
                if out.len() > LONGEST {
                    return None;
                }
                // After an alias that ends in a blank the next word can be one.
                if !value.ends_with([' ', '\t']) {
                    break;
                }
            }
        }
        out.push_str(&line[at..]);
        Some(out)
    }
}

/// The names and values in what bash's `alias -p` prints: `alias x='it'\''s'`.
fn listed(list: &str) -> Vec<(String, String)> {
    let mut found = vec![];
    let mut rest = list;
    while let Some((name, after)) = rest.split_once('=') {
        let name = name.trim_start();
        let name = name.strip_prefix("alias ").unwrap_or(name);
        let name = name.strip_prefix("-- ").unwrap_or(name);
        let mut value = String::new();
        let mut quoted = false;
        let mut chars = after.char_indices();
        let mut end = after.len();
        while let Some((i, c)) = chars.next() {
            match c {
                '\'' => quoted = !quoted,
                '\\' if !quoted => value.extend(chars.next().map(|(_, c)| c)),
                '\n' if !quoted => {
                    end = i;
                    break;
                }
                _ => value.push(c),
            }
        }
        found.push((name.to_owned(), value));
        rest = &after[end..];
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        let sent = [
            "all=ls -l",
            "als=ls -G",
            "agst=git status",
            "agp=git push --token hunter2",
            "asudo=sudo ",
            "at=time",
            "aself=self -x",
            "aone=two",
            "atwo=one -x",
            "adel=rm -r",
            "a..=cd ..",
            "ahalf=ls |",
            "aexport=rm",
            "gG=| grep",
            "stxt=less",
            "fdeploy",
            "fcd",
            "fgrep",
            ".",
            "",
        ];
        Names::read(&sent.join("\0")).unwrap()
    }

    fn rated(line: &str) -> (Tier, String) {
        let risk = names().rate(risk::assess(line), line, false).0;
        (risk.tier, risk.reasons.join("; "))
    }

    #[test]
    fn an_alias_is_rated_by_what_it_stands_for() {
        for line in [
            "ll",
            "cd x && ls",
            "gst",
            "..; ll",
            "time ll",
            "echo $(ll)",
            "echo gp del",
        ] {
            assert_eq!(rated(line), (Tier::Read, String::new()), "{line}");
        }
        for (line, tier, why) in [
            ("gp", Tier::WriteWide, "runs your alias `gp`"),
            ("cd x; del y", Tier::WriteWide, "runs your alias `del`"),
            ("del ~", Tier::Privileged, "runs your alias `del`"),
            ("sudo del /", Tier::Privileged, ""),
            ("one", Tier::WriteWide, "runs your alias `one`"),
            ("self", Tier::WriteWide, "runs your alias `self`"),
        ] {
            let (got, reasons) = rated(line);
            assert_eq!(got, tier, "{line}: {reasons}");
            assert!(reasons.contains(why), "{line}: {reasons}");
        }
        // Quoted, or run by something else, it is no alias.
        for line in ["\\ls", "'ls'", "command ls"] {
            assert_eq!(names().expand(line).unwrap().1, [], "{line}");
        }
    }

    #[test]
    fn what_an_alias_stands_for_stays_here() {
        for line in ["gp", "gp; rm x", "gp; sudo x", "eval gp", "t gp"] {
            let (_, reasons) = rated(line);
            assert!(
                !reasons.contains("hunter2") && !reasons.contains("token"),
                "{reasons}"
            );
        }
    }

    #[test]
    fn a_function_can_do_anything_but_cd_is_cd() {
        assert_eq!(rated("cd x"), (Tier::Read, String::new()));
        for line in ["deploy", "\"deploy\" x", "time deploy", "echo $(deploy)"] {
            let (tier, reasons) = rated(line);
            assert_eq!(tier, Tier::WriteWide, "{line}");
            assert!(
                reasons.contains("your function `deploy`"),
                "{line}: {reasons}"
            );
        }
        assert_eq!(rated("ls | grep x").0, Tier::WriteWide);
        assert_eq!(rated("ls | command grep x").0, Tier::Read);
        assert_eq!(rated("echo deploy").0, Tier::Read);
    }

    #[test]
    fn what_hm_cannot_follow_is_no_read() {
        for line in ["ls G x", "ls; half", "eval 'll'", "export X=1", "t gst"] {
            let (tier, reasons) = rated(line);
            assert_eq!(tier, Tier::WriteWide, "{line}: {reasons}");
        }
    }

    #[test]
    fn aliases_do_not_grow_without_end() {
        let mut sent = String::new();
        for i in 0..60 {
            sent += &format!("aa{i}=a{0}; a{0}\0", i + 1);
        }
        let names = Names::read(&(sent + ".\0")).unwrap();
        assert!(names.expand("a0").is_none());
    }

    #[test]
    fn both_shells_lists_are_read() {
        assert!(Names::read("fx\0").is_none());
        let names = Names::read(
            "Aalias a='it'\\''s \"x\"'\nalias b='two\nlines = 2'\nalias -- -='cd -'\nc='posix'\n\0Ff1\nf2\n\0.\0",
        )
        .unwrap();
        for (name, value) in [
            ("a", "it's \"x\""),
            ("b", "two\nlines = 2"),
            ("-", "cd -"),
            ("c", "posix"),
        ] {
            assert_eq!(names.aliases[name], value);
        }
        assert!(names.has("f1") && names.has("f2") && names.has("a") && !names.has("f3"));
        assert!(self::names().has("notes.txt") && !self::names().has("notes.md"));
    }

    #[test]
    fn a_request_names_them() {
        let found = names().named_in("run deploy, then `gst`. deploy!");
        assert_eq!(found, ["deploy", "gst"]);
        assert!(names().named_in("deployment status").is_empty());
    }
}
