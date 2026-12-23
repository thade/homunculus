//! The risk tier of a command, from its parse and never from the model.
//!
//! The read tier is an allowlist all the way down: a program must be in the
//! table with every flag it is given (`table.rs`), and every piece of syntax
//! must be one this file knows. Anything else rounds up, so a gap here costs
//! a keypress and not a file. See docs/design.md, Risk tiers.

mod table;
mod word;

use tree_sitter::{Node, Parser, Tree};

use crate::model::{Proposal, Tier};
use word::Word;

/// A tier and why it is not a lower one, in words for the badge. The reasons
/// may quote the command, so they are escaped like it when shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Risk {
    pub tier: Tier,
    pub reasons: Vec<String>,
}

impl From<Tier> for Risk {
    fn from(tier: Tier) -> Self {
        Self {
            tier,
            reasons: vec![],
        }
    }
}

impl Risk {
    /// Rounds up to `tier`, keeping only the reasons for the highest one.
    fn raise(&mut self, tier: Tier, reason: impl Into<String>) {
        if tier > self.tier {
            *self = tier.into();
        }
        let reason = reason.into();
        if tier == self.tier && tier > Tier::Read && !self.reasons.contains(&reason) {
            self.reasons.push(reason);
        }
    }
}

/// How deep a command may nest before hm stops reading: far past anything
/// written on purpose, and short of the stack.
const MAX_DEPTH: usize = 200;

/// The risk of a proposal. A gap to fill in, `<host>`, reads as the word it
/// stands for: such a command goes to the prompt and never runs as it is.
pub fn of(p: &Proposal) -> Risk {
    let filled = p.placeholders.iter().fold(p.command.clone(), |cmd, name| {
        let name = name.trim_matches(['<', '>']);
        let plain = |c: char| c.is_alphanumeric() || " _-./".contains(c);
        if name.chars().all(plain) {
            cmd.replace(&format!("<{name}>"), "x")
        } else {
            cmd
        }
    });
    assess(&filled)
}

/// The tier of `cmd` as bash would run it.
pub fn assess(cmd: &str) -> Risk {
    assess_at(cmd, 0)
}

fn assess_at(cmd: &str, depth: usize) -> Risk {
    let mut walk = Walk {
        src: cmd,
        risk: Tier::Read.into(),
        fetches: mentions(cmd, table::FETCHERS),
        depth,
    };
    // Bash splits words on space, tab and line break only. The parser is
    // looser, so it would see two words where bash sees one.
    let odd = |c: char| (c.is_control() || c.is_whitespace()) && !matches!(c, ' ' | '\t' | '\n');
    if cmd.contains(odd) {
        walk.wide("has hidden characters in it");
    }
    match parse(cmd) {
        Some(tree) => {
            if tree.root_node().has_error() {
                walk.wide(UNREADABLE);
                // The tree is a guess now, so look for the worst by name too.
                if mentions(cmd, table::ROOT) || mentions(cmd, table::DANGER) {
                    walk.risk.raise(Tier::Privileged, UNREADABLE);
                }
            }
            walk.node(tree.root_node());
        }
        None => walk.wide(UNREADABLE),
    }
    walk.risk
}

const UNREADABLE: &str = "hm cannot fully read this command";

fn parse(cmd: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .ok()?;
    parser.parse(cmd, None)
}

/// Whether any word of the text, wherever it is, names one of the programs.
fn mentions(cmd: &str, programs: &[(&str, &str)]) -> bool {
    cmd.split(|c: char| !(c.is_alphanumeric() || "_-.+".contains(c)))
        .any(|w| table::reason(programs, w).is_some())
}

/// Whether a program only reads with these arguments. Looks through the
/// programs that run another, `xargs` and `find -exec`, which add arguments
/// nobody has seen yet: a file can be called `-delete`. `depth` is how many
/// programs run this one.
fn reads(words: &[Word], depth: usize) -> Result<(), Option<String>> {
    let (first, args) = words.split_first().ok_or(None)?;
    let path = first.fixed().ok_or(None)?;
    let name = match path.rsplit_once('/') {
        None => path,
        Some((dir, name)) if table::STANDARD_DIRS.contains(&dir) => name,
        Some(_) => return Err(None),
    };
    let refused = match table::read_only(name, args) {
        Ok(()) => return Ok(()),
        Err(why) => why,
    };
    if depth > 8 {
        return Err(None);
    }
    match name {
        "xargs" => {
            let table::Xargs { program, gap } = table::xargs(args).ok_or(None)?;
            let mut inner = args[program..].to_vec();
            if inner.is_empty() {
                return Ok(());
            }
            match gap {
                Some(gap) => inner.iter_mut().for_each(|w| *w = w.filled(&gap, "")),
                None => inner.push(Word::several()),
            }
            reads(&inner, depth + 1)
        }
        "find" => find_reads(args, depth),
        _ => match table::wrapper(name) {
            Some(w) if w.transparent => {
                let at = w.inner(args).ok_or(None)?;
                if !table::adds_nothing(&args[..at]) {
                    return Err(None);
                }
                reads(&args[at..], depth + 1)
            }
            _ => Err(refused),
        },
    }
}

/// `find` with an `-exec` or more in it.
fn find_reads(args: &[Word], depth: usize) -> Result<(), Option<String>> {
    let is = |w: &Word, list: &[&str]| w.fixed().is_some_and(|t| list.contains(&t));
    // Each `-exec` stands as `-true` in what is left for find itself.
    let mut own = vec![];
    let mut i = 0;
    while let Some(w) = args.get(i) {
        i += 1;
        if !is(w, &["-exec", "-execdir", "-ok", "-okdir"]) {
            own.push(w.clone());
            continue;
        }
        // Where it ends. BSD find takes any word that starts with `;`, and so
        // could a variable: what follows would be find's own again.
        let from = i;
        let end = loop {
            let end = args.get(i).ok_or(None)?;
            let after_gap = i > from && is(&args[i - 1], &["{}"]);
            if end.may_be_flag()
                || end.text.starts_with(';')
                || (after_gap && end.text.starts_with('+'))
            {
                break end;
            }
            i += 1;
        };
        if !is(end, &[";", "+"]) {
            return Err(Some(format!("hm cannot tell where `{}` ends", w.text)));
        }
        // A name starts with the folder find was given, so it is no option,
        // unless find goes to each folder first. With a `:` it could still
        // be another machine or a URL.
        let here = is(w, &["-exec", "-ok"]) && !args[..from].iter().any(|w| w.text.contains(':'));
        let prefix = if here { "./" } else { "" };
        let mut inner: Vec<_> = args[from..i]
            .iter()
            .map(|w| w.filled("{}", prefix))
            .collect();
        if is(end, &["+"])
            && let Some(names) = inner.last().cloned()
        {
            // As many as it takes to be over any limit in the table.
            inner.extend([names.clone(), names]);
        }
        reads(&inner, depth + 1)?;
        own.push(Word {
            text: "-true".into(),
            splits: false,
        });
        i += 1;
    }
    table::read_only("find", &own)
}

struct Walk<'a> {
    src: &'a str,
    risk: Risk,
    /// The command downloads something somewhere.
    fetches: bool,
    depth: usize,
}

impl<'a> Walk<'a> {
    fn wide(&mut self, reason: impl Into<String>) {
        self.risk.raise(Tier::WriteWide, reason);
    }

    fn text(&self, n: Node) -> &'a str {
        &self.src[n.byte_range()]
    }

    fn node(&mut self, n: Node) {
        if self.depth > MAX_DEPTH {
            // What is below is unread, sudo included.
            return self.risk.raise(Tier::Privileged, UNREADABLE);
        }
        self.depth += 1;
        self.visit(n);
        self.depth -= 1;
    }

    fn children(&mut self, n: Node) {
        for i in 0..n.child_count() {
            if let Some(c) = n.child(i) {
                self.node(c);
            }
        }
    }

    fn visit(&mut self, n: Node) {
        if n.is_error() || n.is_missing() {
            self.wide(UNREADABLE);
            return self.children(n);
        }
        // Punctuation and keywords; what they mean is in the parent's kind.
        if !n.is_named() {
            return;
        }
        match n.kind() {
            // Text the shell leaves alone.
            "raw_string" | "ansi_c_string" => return,
            "comment" => {
                // `a#b` and `(a b)#c` are words to bash and not comments.
                let before = self.src[..n.start_byte()].chars().next_back();
                if before.is_some_and(|c| !c.is_whitespace()) {
                    self.wide(UNREADABLE);
                }
                return;
            }

            "program"
            | "list"
            | "pipeline"
            | "subshell"
            | "do_group"
            | "if_statement"
            | "elif_clause"
            | "else_clause"
            | "while_statement"
            | "case_statement"
            | "case_item"
            | "negated_command"
            | "command_substitution"
            | "process_substitution"
            | "redirected_statement"
            | "variable_assignments"
            | "array"
            | "parenthesized_expression"
            | "unary_expression"
            | "ternary_expression"
            | "postfix_expression"
            | "command_name"
            | "string"
            | "translated_string"
            | "concatenation"
            | "simple_expansion"
            | "brace_expression"
            | "herestring_redirect"
            | "heredoc_body"
            | "word"
            | "number"
            | "string_content"
            | "variable_name"
            | "special_variable_name"
            | "file_descriptor"
            | "regex"
            | "extglob_pattern"
            | "heredoc_content"
            | "heredoc_start"
            | "heredoc_end" => {}

            "command" => self.command(n),
            "test_command" => self.test(n),
            "file_redirect" => self.redirect(n),
            "heredoc_redirect" => {
                // With a quoted end word the body is text.
                let quoted = self.heredoc(n);
                for i in 0..n.child_count() {
                    if let Some(c) = n.child(i)
                        && !(quoted && c.kind() == "heredoc_body")
                    {
                        self.node(c);
                    }
                }
                return;
            }
            "variable_assignment" => self.assignment(n, None),
            "for_statement" => {
                if let Some(v) = n.child_by_field_name("variable") {
                    self.sets(self.text(v));
                }
            }
            "expansion" => self.expansion(n),
            "subscript" => {
                let index = n.child_by_field_name("index").map(|i| self.text(i));
                if !index.is_some_and(plain_index) {
                    self.wide(ARITHMETIC);
                }
            }
            "arithmetic_expansion" | "c_style_for_statement" => self.arithmetic(n),
            "compound_statement" => {
                if self.text(n).starts_with("((") {
                    self.arithmetic(n);
                }
            }
            "binary_expression" => self.comparison(n),
            "test_operator" => {
                // `-v 'a[$(…)]'` evaluates the index.
                if matches!(self.text(n), "-v" | "-R") {
                    self.wide(ARITHMETIC);
                }
            }
            "declaration_command" | "unset_command" => {
                self.wide("changes the shell's variables");
            }
            "function_definition" => self.wide("defines a function"),
            other => self.wide(format!("hm does not know this syntax ({other})")),
        }
        self.unparsed(n);
        self.children(n);
    }

    /// Text the parser left out of the tree must be nothing the shell would
    /// act on, or this file would never see it.
    fn unparsed(&mut self, n: Node) {
        let prose = matches!(
            n.kind(),
            "string" | "heredoc_body" | "translated_string" | "expansion"
        );
        let mut gaps = vec![];
        if n.child_count() == 0 {
            let text = self.text(n);
            let pattern = matches!(n.kind(), "regex" | "extglob_pattern");
            let substitutes = pattern && (text.contains("<(") || text.contains(">("));
            let word = matches!(n.kind(), "word" | "number" | "variable_name");
            if acts(text) || substitutes || (word && separates(text)) {
                self.wide(UNREADABLE);
            }
            return;
        }
        let mut at = n.start_byte();
        for i in 0..n.child_count() {
            if let Some(c) = n.child(i) {
                gaps.push(at..c.start_byte().max(at));
                at = at.max(c.end_byte());
            }
        }
        gaps.push(at..n.end_byte().max(at));
        for gap in gaps {
            let text = &self.src[gap];
            let fine = if prose {
                !acts(text)
            } else if n.kind() == "simple_expansion" {
                text.is_empty()
            } else {
                text.replace("\\\n", "").trim().is_empty()
            };
            if !fine {
                self.wide(UNREADABLE);
            }
        }
    }

    /// Whether the body of a here-document is plain text. Checks that it ends
    /// where bash ends it, at the first line that is the end word and nothing
    /// else: what the parser takes for commands after it may still be body,
    /// and the other way round.
    fn heredoc(&mut self, n: Node) -> bool {
        let part = |kind| {
            (0..n.child_count())
                .filter_map(|i| n.child(i))
                .find(|c| c.kind() == kind)
        };
        let (Some(start), Some(end)) = (part("heredoc_start"), part("heredoc_end")) else {
            self.wide(UNREADABLE);
            return false;
        };
        let word = self.text(start);
        let quoted = |q| word.strip_prefix(q).and_then(|w: &str| w.strip_suffix(q));
        let bare = quoted('\'').or_else(|| quoted('"')).unwrap_or(word);
        let is_end = |line: &str| line.trim_start_matches('\t') == bare;
        let from = self.src[..end.start_byte()]
            .rfind('\n')
            .map_or(0, |i| i + 1);
        let last = self.src[from..].split('\n').next().unwrap_or_default();
        let early = part("heredoc_body").is_some_and(|b| {
            let to = from.max(b.start_byte());
            self.src[b.start_byte()..to].lines().any(is_end)
        });
        let plain = !bare.is_empty() && bare.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !plain || early || !is_end(last) {
            self.wide(UNREADABLE);
        }
        word != bare
    }

    /// `[ … ]` is a command like any other, so `<`, `|`, `&` and a line break
    /// in it mean what they do elsewhere. The parser reads it as `[[ … ]]`,
    /// where they compare, though `<(` runs a command in both.
    fn test(&mut self, n: Node) {
        if self.text(n).starts_with("[[") {
            if any(n, &|c| {
                matches!(self.text(c), "<" | ">") && self.src[c.end_byte()..].starts_with('(')
            }) {
                self.wide(UNREADABLE);
            }
            return;
        }
        let mut todo = vec![n];
        while let Some(n) = todo.pop() {
            let mut at = n.start_byte();
            for c in (0..n.child_count()).filter_map(|i| n.child(i)) {
                let known =
                    c.is_named() || matches!(self.text(c), "[" | "]" | "!" | "=" | "==" | "!=");
                if !known || self.src[at..c.start_byte().max(at)].contains('\n') {
                    self.wide(UNREADABLE);
                }
                at = c.end_byte();
                if matches!(c.kind(), "binary_expression" | "unary_expression") {
                    todo.push(c);
                }
            }
        }
    }

    fn command(&mut self, n: Node) {
        let mut words = vec![];
        let mut assigned = vec![];
        let mut cursor = n.walk();
        for (i, c) in n.children(&mut cursor).enumerate() {
            match n.field_name_for_child(i as u32) {
                Some("name" | "argument") => words.push(Word::read(c, self.src)),
                _ if c.kind() == "variable_assignment" => assigned.push(c),
                _ => {}
            }
        }
        let program = words.first().and_then(Word::fixed);
        for a in assigned {
            self.assignment(a, program);
        }
        self.run(&words);
    }

    /// A program and its arguments.
    fn run(&mut self, words: &[Word]) {
        if self.depth > MAX_DEPTH {
            return self.risk.raise(Tier::Privileged, UNREADABLE);
        }
        self.depth += 1;
        self.program(words);
        self.depth -= 1;
    }

    fn program(&mut self, words: &[Word]) {
        let Some((first, args)) = words.split_first() else {
            return;
        };
        let Some(path) = first.fixed().filter(|p| !p.is_empty()) else {
            return self.wide("runs a program only known when it runs");
        };
        let refused = match reads(words, 0) {
            Ok(()) => return,
            Err(why) => why,
        };
        let name = path.rsplit_once('/').map_or(path, |(_, name)| name);

        if let Some(why) = table::reason(table::ROOT, name) {
            self.risk.raise(Tier::Privileged, why);
        } else if let Some(why) = table::reason(table::DANGER, name) {
            return self.risk.raise(Tier::Privileged, why);
        }
        if let Some(wrapper) = table::wrapper(name) {
            return self.wrapped(name, args, wrapper, refused);
        }
        if table::interprets(name) {
            return self.interpreter(name, args);
        }
        match name {
            "find" | "fd" | "fdfind" => return self.found(name, args, refused),
            "rm" | "chmod" | "chown" | "chgrp" if table::recursive(args) => {
                for target in args.iter().filter(|w| !w.is_flag()) {
                    if let Some(what) = target.vital() {
                        let verb = if name == "rm" {
                            "deletes everything in"
                        } else {
                            "changes permissions on everything in"
                        };
                        self.risk.raise(Tier::Privileged, format!("{verb} {what}"));
                    }
                }
            }
            _ => {}
        }
        self.wide(
            table::write_reason(name, args)
                .or(refused)
                .unwrap_or_else(|| format!("hm does not know {}", quote(name))),
        );
    }

    /// A program that runs the program in its arguments.
    fn wrapped(&mut self, name: &str, args: &[Word], w: table::Wrapper, refused: Option<String>) {
        let at = w.inner(args);
        if w.transparent && table::adds_nothing(&args[..at.unwrap_or(0)]) {
            return match at {
                Some(i) => self.run(&args[i..]),
                None if args.is_empty() => {}
                None => self.wide(format!("hm does not know how {} is used here", quote(name))),
            };
        }
        self.delegate(name, at.map_or(&[], |i| &args[i..]), refused);
    }

    /// `inner` runs, out of sight of the shell: write-wide at least, and
    /// more if it is worse than that. `refused` is why it did not pass for
    /// reading, if that is known.
    fn delegate(&mut self, name: &str, inner: &[Word], refused: Option<String>) {
        let mut sub = Walk {
            src: self.src,
            risk: Tier::Read.into(),
            fetches: self.fetches,
            depth: self.depth + 1,
        };
        match inner.first().and_then(Word::fixed) {
            // `watch 'ps | grep x'`: a command line, not a program.
            Some(line) if line.contains(char::is_whitespace) => {
                sub.risk = assess_at(&join(inner), self.depth + 1);
            }
            _ if self.depth < MAX_DEPTH => sub.run(inner),
            _ => sub.risk.raise(Tier::Privileged, UNREADABLE),
        }
        // Under sudo the badge says what is run as root as well.
        let tier = sub.risk.tier.max(Tier::WriteWide).max(self.risk.tier);
        if sub.risk.tier == Tier::Read {
            let what = inner.first().and_then(Word::fixed).map_or_else(
                || match name {
                    "ssh" => "connects to another machine".to_owned(),
                    _ => format!("{} runs another program", quote(name)),
                },
                |i| format!("{} runs {}", quote(name), quote(i)),
            );
            if table::reason(table::ROOT, name).is_none() {
                self.wide(refused.unwrap_or(what));
            }
        }
        for why in sub.risk.reasons {
            self.risk.raise(tier, why);
        }
    }

    /// `find … -exec`, `-delete`, and the like.
    fn found(&mut self, name: &str, args: &[Word], refused: Option<String>) {
        let is = |w: &Word, list: &[&str]| w.fixed().is_some_and(|t| list.contains(&t));
        let execs: &[&str] = match name {
            "find" => &["-exec", "-execdir", "-ok", "-okdir"],
            _ => &["-x", "-X", "--exec", "--exec-batch"],
        };
        let mut plain = true;
        for (i, w) in args.iter().enumerate() {
            if is(w, execs) {
                let rest = &args[i + 1..];
                // Up to the next `-exec` if that comes first: this loop gets
                // to it, and reading it at each level would take forever.
                let end = rest
                    .iter()
                    .position(|w| is(w, &[";", "+"]) || is(w, execs))
                    .unwrap_or(rest.len());
                self.delegate(name, &rest[..end], refused.clone());
                plain = false;
            } else if name == "find" && is(w, &["-delete"]) {
                self.wide("deletes files");
                plain = false;
            } else if name == "find" && is(w, &["-fprint", "-fprint0", "-fprintf", "-fls"]) {
                self.wide("writes a file");
                plain = false;
            }
        }
        if plain {
            self.wide(refused.unwrap_or_else(|| format!("hm does not know {}", quote(name))));
        }
    }

    /// A shell or a language: the code it runs is text to hm. A shell's own
    /// `-c` string can be read like any other command.
    fn interpreter(&mut self, name: &str, args: &[Word]) {
        let inline = args.iter().position(|w| {
            w.fixed().is_some_and(|t| {
                t.starts_with('-') && !t.starts_with("--") && t.ends_with(['c', 'e', 'm', 'r'])
            })
        });
        let code = match name {
            "eval" => Some(args),
            _ => inline.map(|i| &args[i + 1..]).map(|r| &r[..r.len().min(1)]),
        };
        let known = code.is_some_and(|c| !c.is_empty() && c.iter().all(|w| w.fixed().is_some()));
        if self.fetches && !known {
            self.risk
                .raise(Tier::Privileged, "runs code straight from the network");
            return;
        }
        if let Some(code) = code
            && known
            && table::is_shell(name)
        {
            let inner = assess_at(&join(code), self.depth + 1);
            for why in &inner.reasons {
                self.risk.raise(inner.tier, why.clone());
            }
            if inner.tier > Tier::Read {
                return;
            }
        }
        self.wide(format!("runs code with {}", quote(name)));
    }

    fn redirect(&mut self, n: Node) {
        let op = (0..n.child_count())
            .filter_map(|i| n.child(i))
            .filter(|c| !c.is_named())
            .map(|c| self.text(c))
            .collect::<String>();
        let Some(dest) = n.child_by_field_name("destination") else {
            return; // `2>&-` closes it
        };
        // `2>&1`, and `> >(cmd)`, whose command is visited like any other.
        if (op.ends_with('&') && dest.kind() == "number") || dest.kind() == "process_substitution" {
            return;
        }
        let to = Word::read(dest, self.src);
        let path = to.fixed();
        if path.is_some_and(|p| p.starts_with("/dev/tcp/") || p.starts_with("/dev/udp/")) {
            return self.wide("opens a network connection");
        }
        if !op.contains('>') {
            return;
        }
        match path {
            Some("/dev/null" | "/dev/stdout" | "/dev/stderr" | "/dev/tty") => {}
            Some(p) if p.starts_with("/dev/fd/") => {}
            Some(p) if p.starts_with("/dev/") => self
                .risk
                .raise(Tier::Privileged, format!("writes straight to {}", quote(p))),
            Some(p) => self.wide(format!("writes {}", quote(p))),
            None => self.wide("writes a file"),
        }
    }

    /// `NAME=…`, alone or in front of `program`.
    fn assignment(&mut self, n: Node, program: Option<&str>) {
        let Some(name) = n.child_by_field_name("name") else {
            return self.wide(UNREADABLE);
        };
        if name.kind() == "subscript" {
            return self.wide(ARITHMETIC);
        }
        let name = self.text(name);
        // In front of a command it is visited twice, and the visit that does
        // not know the program must not be the one that decides.
        let prefix = n.parent().is_some_and(|p| p.kind() == "command");
        if prefix && program.is_none() {
            return;
        }
        if name == "IFS" && (program == Some("read") || !prefix) {
            return;
        }
        if name == "LANG" || name == "TZ" || name.starts_with("LC_") {
            let value = n
                .child_by_field_name("value")
                .map(|v| Word::read(v, self.src));
            let plain = value.as_ref().is_none_or(|v| {
                v.fixed()
                    .is_some_and(|t| !t.starts_with(['/', ':', '.']) && !t.contains(".."))
            });
            if plain {
                return;
            }
        }
        self.sets(name);
    }

    /// A variable gets a value. The ones that change how programs run are in
    /// capitals, but for a few (`table::SPECIAL_VARS`).
    fn sets(&mut self, name: &str) {
        if !table::harmless_var(name) {
            self.wide(format!("sets {}", quote(name)));
        }
    }

    fn arithmetic(&mut self, n: Node) {
        if any(n, &|c| {
            matches!(
                c.kind(),
                "variable_name"
                    | "special_variable_name"
                    | "word"
                    | "simple_expansion"
                    | "expansion"
                    | "command_substitution"
                    | "subscript"
                    | "string"
                    | "raw_string"
            )
        }) {
            self.wide(ARITHMETIC);
        }
    }

    /// `[[ $x -eq 1 ]]` is arithmetic; `[ "$x" -eq 1 ]` takes numbers only.
    fn comparison(&mut self, n: Node) {
        let op = n.child_by_field_name("operator").map(|o| self.text(o));
        if !matches!(op, Some("-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge")) {
            return;
        }
        let mut up = n;
        while let Some(p) = up.parent().filter(|_| up.kind() != "test_command") {
            up = p;
        }
        if !self.text(up).starts_with("[[") {
            return;
        }
        for side in ["left", "right"] {
            let number = n
                .child_by_field_name(side)
                .is_some_and(|s| self.text(s).parse::<i64>().is_ok());
            if !number {
                self.wide(ARITHMETIC);
            }
        }
    }

    /// `${…}`, by its text: the operators that only pick or trim are known,
    /// and the rest can evaluate what is in the variable.
    fn expansion(&mut self, n: Node) {
        let text = self.text(n);
        let Some(mut s) = text.strip_prefix("${").and_then(|s| s.strip_suffix('}')) else {
            return self.wide(UNREADABLE);
        };
        if s.len() > 1 {
            s = s.strip_prefix('#').unwrap_or(s);
        }
        let end = s
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(s.len());
        let end = if end == 0 && s.starts_with(['@', '*', '#', '?', '$', '-']) {
            1
        } else {
            end
        };
        let (name, mut rest) = s.split_at(end);
        if name.is_empty() {
            return self.wide(ARITHMETIC);
        }
        if let Some((index, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if !plain_index(index) {
                return self.wide(ARITHMETIC);
            }
            rest = after;
        }
        let mut chars = rest.chars();
        match (chars.next(), chars.next()) {
            (None, _) => {}
            (Some(':'), Some('=')) | (Some('='), _) => self.sets(name),
            (Some(':'), Some('-' | '+' | '?')) => {}
            (Some(':'), _) => {
                if !rest
                    .chars()
                    .all(|c| c.is_ascii_digit() || ": -".contains(c))
                {
                    self.wide(ARITHMETIC);
                }
            }
            (Some('-' | '+' | '?' | '#' | '%' | '/' | '^' | ','), _) => {}
            _ => self.wide(ARITHMETIC),
        }
    }
}

/// Bash evaluates a variable used as a number as an expression of its own,
/// and `a[$(rm x)]` is one: `x='a[$(rm x)]'; echo $((x))` deletes x.
const ARITHMETIC: &str = "calculates with a value that bash could run as code";

fn plain_index(i: &str) -> bool {
    matches!(i, "@" | "*") || (!i.is_empty() && i.chars().all(|c| c.is_ascii_digit()))
}

/// Text in which the shell would still substitute something.
fn acts(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => _ = chars.next(),
            '`' => return true,
            '$' if matches!(chars.peek(), Some('(' | '{' | '[')) => return true,
            _ => {}
        }
    }
    false
}

/// Whether a word has something in it that would end it.
fn separates(word: &str) -> bool {
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => _ = chars.next(),
            '<' | '>' | '|' | '&' | ';' | '(' | ')' | '\n' => return true,
            _ => {}
        }
    }
    false
}

/// Whether anything inside a node passes. Not recursive: a tree can be deeper
/// than the stack.
fn any(n: Node, test: &dyn Fn(Node) -> bool) -> bool {
    let mut todo = vec![n];
    while let Some(n) = todo.pop() {
        for c in (0..n.child_count()).filter_map(|i| n.child(i)) {
            if test(c) {
                return true;
            }
            todo.push(c);
        }
    }
    false
}

fn join(words: &[Word]) -> String {
    let words: Vec<_> = words.iter().map(|w| w.text.as_str()).collect();
    words.join(" ")
}

/// A piece of the command in a reason, cut short if it is long.
fn quote(s: &str) -> String {
    const MAX: usize = 40;
    if s.chars().count() > MAX {
        format!("`{}…`", s.chars().take(MAX).collect::<String>())
    } else {
        format!("`{s}`")
    }
}

/// What a command does in the shell itself, not in a subshell or a
/// substitution, whose effects end with them.
#[derive(Default)]
pub(crate) struct Outer {
    /// The programs it runs, builtins and `export` included.
    pub names: Vec<String>,
    /// Whether it sets a variable.
    pub assigns: bool,
}

/// `None` if hm cannot fully read the command.
pub(crate) fn outer(cmd: &str) -> Option<Outer> {
    fn walk(n: Node, src: &str, depth: usize, out: &mut Outer) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        match n.kind() {
            "subshell"
            | "command_substitution"
            | "process_substitution"
            | "function_definition" => return Some(()),
            "variable_assignment" => out.assigns = true,
            // `export`, `unset` and their like are keywords to the parser.
            "declaration_command" | "unset_command" => {
                if let Some(c) = n.child(0) {
                    out.names.push(src[c.byte_range()].to_owned());
                }
            }
            "command" => {
                let name = n.child_by_field_name("name").into_iter();
                let mut cursor = n.walk();
                let mut words = name
                    .chain(n.children_by_field_name("argument", &mut cursor))
                    .map(|w| Word::read(w, src))
                    .skip_while(|w| {
                        matches!(w.fixed(), Some("command" | "builtin" | "time" | "noglob"))
                    });
                // An unknown name still counts as a program being run.
                if let Some(w) = words.next() {
                    out.names.push(w.fixed().unwrap_or_default().to_owned());
                }
                return Some(());
            }
            _ => {}
        }
        for i in 0..n.child_count() {
            if let Some(c) = n.child(i) {
                walk(c, src, depth + 1, out)?;
            }
        }
        Some(())
    }
    let tree = parse(cmd)?;
    if tree.root_node().has_error() {
        return None;
    }
    let mut out = Outer::default();
    walk(tree.root_node(), cmd, 0, &mut out)?;
    Some(out)
}

/// The words of the command that decides the exit code: the last one, not
/// counting those in a substitution. A word that is not fixed is empty.
pub(crate) fn last_command(cmd: &str) -> Option<Vec<String>> {
    let tree = parse(cmd)?;
    let mut last: Option<Node> = None;
    let mut todo = vec![tree.root_node()];
    while let Some(n) = todo.pop() {
        match n.kind() {
            "command_substitution" | "process_substitution" | "function_definition" => continue,
            "command" | "test_command" => {
                if last.is_none_or(|l| l.start_byte() < n.start_byte()) {
                    last = Some(n);
                }
                continue;
            }
            _ => todo.extend((0..n.child_count()).filter_map(|i| n.child(i))),
        }
    }
    let last = last?;
    if last.kind() == "test_command" {
        return Some(vec!["test".into()]);
    }
    let mut cursor = last.walk();
    let words = last
        .child_by_field_name("name")
        .into_iter()
        .chain(last.children_by_field_name("argument", &mut cursor))
        .map(|w| Word::read(w, cmd).fixed().unwrap_or_default().to_owned())
        .collect();
    Some(words)
}

#[cfg(test)]
mod tests;
