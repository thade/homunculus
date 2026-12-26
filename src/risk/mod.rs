//! The risk tier of a command, from its parse and never from the model.
//!
//! The read tier is an allowlist all the way down: a program must be in the
//! table with every flag it is given (`table.rs`), and every piece of syntax
//! must be one this file knows. Anything else rounds up, so a gap here costs
//! a keypress and not a file. See docs/design.md, Risk tiers.

pub mod programs;
mod table;
mod word;

use std::collections::HashSet;
use std::ops::Range;

use tree_sitter::{Node, Parser, Tree};

use crate::model::{Proposal, Tier};
use word::{Word, plain_path};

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
    pub fn raise(&mut self, tier: Tier, reason: impl Into<String>) {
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

/// The risk of a proposal: the higher of its command with the gaps filled in
/// and as it is written. The model says what is a gap, and to the shell
/// `sort <a> b` writes to `b`, which is what runs if the user enters it
/// without filling in `<a>`.
pub fn of(p: &Proposal) -> Risk {
    let filled = assess(&filled(p));
    let mut risk = assess(&fill(&p.command, &p.placeholders, true, "x"));
    if risk.tier <= filled.tier {
        return filled;
    }
    for why in &mut risk.reasons {
        *why = format!("{why} until its gaps are filled in");
    }
    risk
}

/// The command with its gaps filled in with something harmless.
pub fn filled(p: &Proposal) -> String {
    fill(&p.command, &p.placeholders, false, "x")
}

/// The command with `word` in place of each gap; with `harmless`, only of
/// those that cannot do anything if they are left as they are.
fn fill(cmd: &str, gaps: &[String], harmless: bool, word: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || " _-./".contains(c);
    gaps.iter()
        .map(|name| name.trim_matches(['<', '>']))
        .filter(|name| name.chars().all(plain))
        .fold(cmd.to_owned(), |cmd, name| {
            let gap = format!("<{name}>");
            let mut out = String::new();
            let mut rest = cmd.as_str();
            while let Some((before, after)) = rest.split_once(&gap) {
                let word = if harmless && !ends_command(after) {
                    &gap
                } else {
                    word
                };
                out.extend([before, word]);
                rest = after;
            }
            out + rest
        })
}

/// Whether nothing for a `>` to write to follows it. That is an error to a
/// shell, which then runs none of the line. `>|x` and `>&x` do write.
fn ends_command(after: &str) -> bool {
    let next = after.trim_start_matches([' ', '\t']);
    next.is_empty()
        || next.starts_with(['\n', ';', ')'])
        || (next.len() < after.len() && next.starts_with(['|', '&']))
}

/// The tier of `cmd` as bash would run it.
pub fn assess(cmd: &str) -> Risk {
    assess_at(cmd, 0)
}

fn assess_at(cmd: &str, depth: usize) -> Risk {
    let fetches = mentions(cmd, table::FETCHERS) || names_network_path(cmd);
    let mut walk = Walk::new(cmd, fetches, depth);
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

/// The place a `cd` goes to, if it is one that nobody means to empty.
fn goes_to(words: &[Word]) -> Option<String> {
    let (first, args) = words.split_first()?;
    match first.fixed()? {
        "cd" | "pushd" => match args.iter().find(|w| !w.is_flag()) {
            Some(to) => to.vital(),
            None => args.is_empty().then(|| "your home folder".into()),
        },
        // `time cd /`
        name => {
            let w = table::wrapper(name).filter(|w| w.transparent)?;
            goes_to(&args[w.inner(args)?..])
        }
    }
}

const FROM_NETWORK: &str = "runs code straight from the network";

/// The kinds of node that are a word, or part of one.
const WORDS: &[&str] = &[
    "word",
    "number",
    "string",
    "raw_string",
    "ansi_c_string",
    "translated_string",
    "concatenation",
    "simple_expansion",
    "expansion",
    "arithmetic_expansion",
    "command_substitution",
    "process_substitution",
    "brace_expression",
    "extglob_pattern",
    "regex",
];

/// The words of a `command`, its name first, in the order bash reads them.
/// The one place that knows where they are, as not all are inside it: to the
/// parser the words after a redirect are more of its destination, so in
/// `find . 2>/dev/null -delete` find would seem to have one argument.
fn words_of(command: Node) -> Vec<Node> {
    let mut words = vec![];
    let mut cursor = command.walk();
    for (i, c) in command.children(&mut cursor).enumerate() {
        match command.field_name_for_child(i as u32) {
            Some("name" | "argument") => words.push(c),
            _ => after_redirect(c, &mut words),
        }
    }
    // A redirect after a pipe or a list is around all of it, and belongs to
    // the last command in it.
    let mut at = command;
    while let Some(up) = at.parent() {
        let last = up.named_child_count().checked_sub(1);
        match up.kind() {
            "redirected_statement" if up.child_by_field_name("body") == Some(at) => {
                for c in (0..up.child_count()).filter_map(|i| up.child(i)) {
                    after_redirect(c, &mut words);
                }
            }
            "negated_command" | "list" | "pipeline"
                if last.and_then(|i| up.named_child(i as u32)) == Some(at) => {}
            _ => break,
        }
        at = up;
    }
    words.sort_by_key(Node::start_byte);
    words
}

/// The words that follow a redirect's own, if this is one.
fn after_redirect<'t>(redirect: Node<'t>, words: &mut Vec<Node<'t>>) {
    let mut cursor = redirect.walk();
    let field = |i: usize| redirect.field_name_for_child(i as u32);
    match redirect.kind() {
        "file_redirect" => {
            let targets = redirect.children(&mut cursor).enumerate();
            let targets = targets.filter(|(i, _)| field(*i) == Some("destination"));
            words.extend(targets.skip(1).map(|(_, c)| c));
        }
        "heredoc_redirect" => {
            for (i, c) in redirect.children(&mut cursor).enumerate() {
                match field(i) {
                    Some("argument") => words.push(c),
                    Some("redirect") => after_redirect(c, words),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn parse(cmd: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .ok()?;
    parser.parse(cmd, None)
}

/// Whether any word of the text, wherever it is, names one of the programs:
/// `curl` and `'c'url`.
fn mentions(cmd: &str, programs: &[(&str, &str)]) -> bool {
    [cmd, &unquoted(cmd)].iter().any(|text| {
        text.split(|c: char| !(c.is_alphanumeric() || "_-.+".contains(c)))
            .any(|w| table::reason(programs, w).is_some())
    })
}

fn unquoted(cmd: &str) -> String {
    cmd.replace(['\'', '"', '\\'], "")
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
    /// The words that stand after a redirect and that `command` has read.
    claimed: HashSet<usize>,
    /// The place a `cd` so far went to, if it is one nobody means to empty.
    /// Never unset, though a subshell may have ended.
    at: Option<String>,
}

impl<'a> Walk<'a> {
    fn new(src: &'a str, fetches: bool, depth: usize) -> Self {
        Self {
            src,
            risk: Tier::Read.into(),
            fetches,
            depth,
            claimed: HashSet::new(),
            at: None,
        }
    }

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
            "file_redirect" => {
                self.redirect(n);
                self.leftover(n);
            }
            "heredoc_redirect" => {
                self.leftover(n);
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
        self.misplaced(n);
        self.children(n);
    }

    /// The words after a redirect must have been read with their command,
    /// which is visited first: `find . 2>/dev/null -delete` deletes.
    fn leftover(&mut self, n: Node) {
        let mut words = vec![];
        after_redirect(n, &mut words);
        if words.iter().any(|w| !self.claimed.contains(&w.id())) {
            self.wide(UNREADABLE);
        }
    }

    /// A word may only be where something here gives it a meaning. Anywhere
    /// else it is one that nothing has checked.
    fn misplaced(&mut self, n: Node) {
        let words = |n: Node| {
            (0..n.child_count())
                .filter_map(|i| n.child(i))
                .filter(|c| WORDS.contains(&c.kind()))
                .count()
        };
        let most = match n.kind() {
            "herestring_redirect" => 1,
            // As many as there are: these are checked where they are read.
            "command" | "file_redirect" | "heredoc_redirect" | "variable_assignment" => return,
            // Text and tests, whose parts are visited one by one.
            "command_name"
            | "concatenation"
            | "string"
            | "translated_string"
            | "heredoc_body"
            | "expansion"
            | "brace_expression"
            | "array"
            | "subscript"
            | "test_command"
            | "unary_expression"
            | "binary_expression"
            | "ternary_expression"
            | "postfix_expression"
            | "parenthesized_expression"
            | "arithmetic_expansion"
            | "for_statement"
            | "c_style_for_statement"
            | "compound_statement"
            | "case_statement"
            | "case_item" => return,
            _ => 0,
        };
        if words(n) > most {
            self.wide(UNREADABLE);
        }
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
            if any(n, &mut |c| {
                matches!(self.text(c), "<" | ">") && self.src[c.end_byte()..].starts_with('(')
            }) {
                self.wide(UNREADABLE);
            }
            return;
        }
        let mut todo = vec![n];
        while let Some(n) = todo.pop() {
            let mut at = n.start_byte();
            // `[ -n $f ]` is a test of its own making if `$f` is
            // `x -o -v a[$(rm x)]`: from bash 4.2 on, `-v` runs that.
            if (0..n.child_count())
                .filter_map(|i| n.child(i))
                .any(|c| WORDS.contains(&c.kind()) && Word::read(c, self.src).splits)
            {
                self.wide("has an unquoted value in `[ ]` that bash could run as code");
            }
            for c in (0..n.child_count()).filter_map(|i| n.child(i)) {
                let known =
                    c.is_named() || matches!(self.text(c), "[" | "]" | "!" | "=" | "==" | "!=");
                if !known || self.src[at..c.start_byte().max(at)].contains('\n') {
                    self.wide(UNREADABLE);
                }
                at = c.end_byte();
                if c.kind().ends_with("_expression") {
                    todo.push(c);
                }
            }
        }
    }

    fn command(&mut self, n: Node) {
        let nodes = words_of(n);
        self.claimed.extend(nodes.iter().map(Node::id));
        let words: Vec<_> = nodes.iter().map(|w| Word::read(*w, self.src)).collect();
        let mut assigned = vec![];
        for c in (0..n.child_count()).filter_map(|i| n.child(i)) {
            match c.kind() {
                "variable_assignment" => assigned.push(c),
                "file_redirect" | "herestring_redirect" => {}
                _ if self.claimed.contains(&c.id()) => {}
                // A lone `$` is text.
                "$" => {}
                _ => self.wide(UNREADABLE),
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
        if self.at.is_none() {
            self.at = goes_to(words);
        }
        let refused = match reads(words, 0) {
            Ok(()) => return,
            Err(why) => why,
        };
        let (dir, name) = path.rsplit_once('/').unwrap_or_default();
        let name = if name.is_empty() { path } else { name };

        if let Some(why) = table::reason(table::ROOT, name) {
            self.risk.raise(Tier::Privileged, why);
        } else if let Some(why) = table::reason(table::DANGER, name) {
            return self.risk.raise(Tier::Privileged, why);
        }
        if let Some(why) = self.disaster(name, args) {
            return self.risk.raise(Tier::Privileged, why);
        }
        // Downloaded, then run.
        let ours = !path.contains('/') || table::STANDARD_DIRS.contains(&dir);
        if self.fetches && !ours && table::reason(table::FETCHERS, name).is_none() {
            return self.risk.raise(Tier::Privileged, FROM_NETWORK);
        }
        if let Some(wrapper) = table::wrapper(name) {
            return self.wrapped(name, args, wrapper, refused);
        }
        if table::interprets(name) {
            return self.interpreter(name, args);
        }
        if matches!(name, "find" | "fd" | "fdfind") {
            return self.found(name, args, refused);
        }
        self.wide(
            table::write_reason(name, args)
                .or(refused)
                .unwrap_or_else(|| format!("hm does not know {}", quote(name))),
        );
    }

    /// What would go with a place, when nobody means that: see `Word::vital`.
    /// After `cd ~`, `*` is such a place too.
    fn vital(&self, w: &Word) -> Option<String> {
        w.vital().or_else(|| self.at.clone().filter(|_| w.here()))
    }

    /// Why this use of a program is worse than a change to some files, if it
    /// is.
    fn disaster(&self, name: &str, args: &[Word]) -> Option<String> {
        let operands: Vec<_> = args.iter().filter(|w| !w.is_flag()).collect();
        let (last, others) = operands
            .split_last()
            .map_or((None, &[][..]), |(l, o)| (Some(*l), o));
        let all = |verb: &str, places: &[&Word]| {
            let what = places.iter().find_map(|w| self.vital(w))?;
            Some(format!("{verb} everything in {what}"))
        };
        let written = match name {
            "tee" | "truncate" => &operands[..],
            "cp" | "mv" | "install" | "rsync" | "ln" => last.as_slice(),
            _ => &[],
        };
        if let Some(why) = written.iter().find_map(|w| w.fixed().and_then(grave)) {
            return Some(why);
        }
        match name {
            "rm" if table::recursive(args) => all("deletes", &operands),
            "chmod" | "chown" | "chgrp" if table::recursive(args) => {
                all("changes permissions on", &operands)
            }
            "mv" => all("moves", others),
            "rsync" if args.iter().any(|w| w.text.starts_with("--del")) => {
                all("deletes what is not in the copy from", last.as_slice())
            }
            "kill" if args.len() > 1 && args.last().is_some_and(|w| w.text == "-1") => {
                Some("stops every process of yours".into())
            }
            "docker" | "podman" if args.iter().any(whole_disk) => {
                Some("gives a container the whole disk".into())
            }
            _ => table::danger_with(name, args),
        }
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
        let inner = at.map_or(&[][..], |i| &args[i..]);
        // `curl … | xargs -I{} sh -c '{}'`
        if self.fetches
            && let Some(table::Xargs { gap: Some(gap), .. }) = table::xargs(args)
            && name == "xargs"
            && inner
                .first()
                .and_then(Word::fixed)
                .is_some_and(table::interprets)
            && inner.iter().any(|w| w.text.contains(&gap))
        {
            return self.risk.raise(Tier::Privileged, FROM_NETWORK);
        }
        self.delegate(name, inner, refused);
    }

    /// `inner` runs, out of sight of the shell: write-wide at least, and
    /// more if it is worse than that. `refused` is why it did not pass for
    /// reading, if that is known.
    fn delegate(&mut self, name: &str, inner: &[Word], refused: Option<String>) {
        let mut sub = Walk::new(self.src, self.fetches, self.depth + 1);
        sub.at.clone_from(&self.at);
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
                let program = rest.first().and_then(Word::fixed).unwrap_or_default();
                let program = program.rsplit('/').next().unwrap_or_default();
                if let ("rm" | "mv" | "chmod" | "chown" | "chgrp", Some(what)) =
                    (program, self.swept(&args[..i]))
                {
                    let why = format!("runs {} on everything in {what}", quote(program));
                    self.risk.raise(Tier::Privileged, why);
                }
                // Up to the next `-exec` if that comes first: this loop gets
                // to it, and reading it at each level would take forever.
                let end = rest
                    .iter()
                    .position(|w| is(w, &[";", "+"]) || is(w, execs))
                    .unwrap_or(rest.len());
                self.delegate(name, &rest[..end], refused.clone());
                plain = false;
            } else if name == "find" && is(w, &["-delete"]) {
                match self.swept(&args[..i]) {
                    Some(what) => self
                        .risk
                        .raise(Tier::Privileged, format!("deletes everything in {what}")),
                    None => self.wide("deletes files"),
                }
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

    /// The place that `find` goes through with next to nothing left out, when
    /// it is one that nobody means to. `args` are those before the action.
    fn swept(&self, args: &[Word]) -> Option<String> {
        let args = &args[args
            .iter()
            .take_while(|w| w.is_flag() && w.text.len() == 2)
            .count()..];
        let starts = args
            .iter()
            .take_while(|w| !w.is_flag() && !matches!(w.text.as_str(), "(" | "!"))
            .count();
        let (starts, tests) = args.split_at(starts);
        if table::find_filters(tests) {
            return None;
        }
        match starts {
            [] => self.at.clone(),
            _ => starts.iter().find_map(|w| self.vital(w)),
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
            _ if table::is_shell(name) => match table::shell_code(args) {
                table::Code::At(i) => Some(&args[i..=i]),
                table::Code::None => None,
                table::Code::Unclear => {
                    let line = join(args);
                    if mentions(&line, table::ROOT) || mentions(&line, table::DANGER) {
                        self.risk.raise(Tier::Privileged, UNREADABLE);
                    }
                    None
                }
            },
            _ => inline.map(|i| &args[i + 1..]).map(|r| &r[..r.len().min(1)]),
        };
        let known = code.is_some_and(|c| !c.is_empty() && c.iter().all(|w| w.fixed().is_some()));
        if self.fetches && !known {
            return self.risk.raise(Tier::Privileged, FROM_NETWORK);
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
        // `{name}>x` sets a variable to the descriptor.
        if self.src[..n.start_byte()].ends_with('}') {
            self.wide(UNREADABLE);
        }
        let to = Word::read(dest, self.src);
        if self.may_connect(dest, &to) {
            return self.wide("opens a network connection");
        }
        if !op.contains('>') {
            return;
        }
        match to.fixed() {
            Some(p) if harmless_target(p) => {}
            Some(p) => match grave(p) {
                Some(why) => self.risk.raise(Tier::Privileged, why),
                None => self.wide(format!("writes {}", quote(p))),
            },
            None => self.wide("writes a file"),
        }
    }

    /// Bash opens a connection for a redirect to `/dev/tcp/host/port`. When
    /// only part of the path is known, it must be a part that rules this out;
    /// or else no `tcp` may be in sight and the variable not be set here,
    /// which leaves `< "$f"` in a loop over files.
    fn may_connect(&self, dest: Node, to: &Word) -> bool {
        const NETWORK: [&str; 2] = ["/dev/tcp/", "/dev/udp/"];
        let start = to.known_start();
        if NETWORK.iter().any(|p| start.starts_with(p)) {
            return true;
        }
        if to.fixed().is_some() || !NETWORK.iter().any(|p| p.starts_with(start)) {
            return false;
        }
        let mut names = vec![];
        any(dest, &mut |c| {
            if c.kind() == "variable_name" {
                names.push(self.text(c));
            }
            false
        });
        let mut root = dest;
        while let Some(up) = root.parent() {
            root = up;
        }
        !start.is_empty()
            || names_network_path(self.src)
            || any(root, &mut |c| {
                c.kind() == "variable_assignment"
                    && c.child_by_field_name("name")
                        .is_some_and(|n| names.contains(&self.text(n)))
            })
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
        if any(n, &mut |c| {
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

/// Whether `/dev/tcp` or `/dev/udp` is in the text, however it is quoted.
fn names_network_path(cmd: &str) -> bool {
    let bare = unquoted(cmd);
    bare.contains("/tcp/") || bare.contains("/udp/")
}

/// A place that takes what is written to it and changes nothing.
fn harmless_target(path: &str) -> bool {
    matches!(
        path,
        "/dev/null" | "/dev/stdout" | "/dev/stderr" | "/dev/tty"
    ) || path
        .strip_prefix("/dev/fd/")
        .is_some_and(|fd| fd.chars().all(|c| c.is_ascii_digit()))
}

/// Why writing to this path is worse than writing a file, if it is.
fn grave(path: &str) -> Option<String> {
    let path = &*plain_path(path);
    if harmless_target(path) || path.starts_with("/dev/shm/") {
        None
    } else if path.starts_with("/dev/") {
        Some(format!("writes straight to {}", quote(path)))
    } else if path.starts_with("/proc/") || path.starts_with("/sys/") {
        Some("changes kernel settings".into())
    } else if path.starts_with("/etc/sudoers") {
        Some("changes who can become root".into())
    } else if matches!(path, "/etc/passwd" | "/etc/shadow" | "/etc/group") {
        Some("changes user accounts".into())
    } else {
        None
    }
}

/// Whether an argument of `docker` puts `/` in the container: `/:/x`, after
/// `-v` or as part of it, or `source=/` in a `--mount`.
fn whole_disk(w: &Word) -> bool {
    let is_root = |path: &str| path.starts_with('/') && plain_path(path) == "/";
    let volume = match w.text.find('/') {
        // `-itv/:/x`, `--volume=/:/x`, `-v=/:/x`
        Some(i) if w.is_flag() => {
            let flag = w.text[..i].trim_end_matches('=');
            let short = !flag.starts_with("--") && flag.ends_with('v');
            if short || flag == "--volume" {
                &w.text[i..]
            } else {
                ""
            }
        }
        _ => &w.text,
    };
    let mount = w.text.strip_prefix("--mount=").unwrap_or(&w.text);
    volume
        .split_once(':')
        .is_some_and(|(from, _)| is_root(from))
        || mount.split(',').any(|part| {
            part.split_once('=')
                .is_some_and(|(k, v)| matches!(k, "source" | "src") && is_root(v))
        })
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
fn any<'t>(n: Node<'t>, test: &mut dyn FnMut(Node<'t>) -> bool) -> bool {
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

/// A name that the shell itself looks up, among its functions and all.
pub(crate) struct Call {
    /// Where it is, and the words after it.
    pub at: Range<usize>,
    pub args: Vec<Range<usize>>,
    /// Without its quotes, if it is known.
    pub name: Option<String>,
    /// Whether it can be an alias here, if it has no quotes.
    pub alias: bool,
}

/// All of them on a line, in order. `None` if hm cannot fully read it.
pub(crate) fn called(cmd: &str) -> Option<Vec<Call>> {
    let tree = parse(cmd).filter(|t| !t.root_node().has_error())?;
    let mut calls = vec![];
    let mut todo = vec![tree.root_node()];
    while let Some(n) = todo.pop() {
        todo.extend((0..n.child_count()).filter_map(|i| n.child(i)));
        if n.kind() != "command" {
            continue;
        }
        let words = words_of(n);
        let mut alias = true;
        for (i, w) in words.iter().enumerate() {
            let name = Word::read(*w, cmd).fixed().map(str::to_owned);
            let args = words[i + 1..].iter().map(Node::byte_range).collect();
            let before = matches!(name.as_deref(), Some("time" | "noglob" | "nocorrect"));
            // `time -p x`
            if i > 0 && name.as_deref().is_some_and(|n| n.starts_with('-')) {
                continue;
            }
            let at = w.byte_range();
            let noglob = name.as_deref() == Some("noglob");
            calls.push(Call {
                at,
                args,
                name,
                alias,
            });
            alias &= !noglob;
            if !before {
                break;
            }
        }
    }
    calls.sort_by_key(|c| c.at.start);
    Some(calls)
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
                    match &src[c.byte_range()] {
                        // `declare -A seen` starts a script as often as not,
                        // so it counts for no more than `seen=()` does.
                        "declare" | "typeset" | "readonly" => out.assigns = true,
                        name => out.names.push(name.to_owned()),
                    }
                }
            }
            "command" => {
                let words: Vec<_> = words_of(n)
                    .into_iter()
                    .map(|w| Word::read(w, src))
                    .skip_while(|w| {
                        matches!(w.fixed(), Some("command" | "builtin" | "time" | "noglob"))
                    })
                    .collect();
                // An unknown name still counts as a program being run.
                let Some((first, args)) = words.split_first() else {
                    return Some(());
                };
                // `eval 'cd x'` is `cd x`, if the code can be known.
                if first.fixed() == Some("eval") && args.iter().all(|w| w.fixed().is_some()) {
                    let code = join(args);
                    let tree = parse(&code).filter(|t| !t.root_node().has_error())?;
                    return walk(tree.root_node(), &code, depth + 1, out);
                }
                out.names.push(first.fixed().unwrap_or_default().to_owned());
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

/// The first program on a line left for editing, after what it is in: `for
/// echo`, `( cd`. Only the beginning has to parse: a gap such as the one in
/// `ls <dir>` can leave a stray `>`. Inside a loop that breaks more, so there
/// it is read with its gaps filled in.
/// Never search later commands, arguments or substitutions for a match.
pub(crate) fn first_program(cmd: &str) -> Option<String> {
    first_of(cmd).or_else(|| first_of(&no_gaps(cmd)))
}

/// The line with a word in place of all that looks like a gap, `<name>`.
fn no_gaps(cmd: &str) -> String {
    let mut out = String::new();
    let mut rest = cmd;
    while let Some((before, after)) = rest.split_once('<') {
        out.push_str(before);
        let plain = |c: char| c.is_alphanumeric() || " _-./".contains(c);
        let name = after
            .split_once('>')
            .filter(|(name, _)| name.starts_with(char::is_alphanumeric) && name.chars().all(plain));
        rest = if let Some((_, after)) = name {
            out.push('x');
            after
        } else {
            out.push('<');
            after
        };
    }
    out + rest
}

fn first_of(cmd: &str) -> Option<String> {
    let tree = parse(cmd)?;
    let mut node = tree.root_node();
    let mut around = String::new();
    loop {
        // What a loop or a group starts with, and then the first of what is in it.
        if matches!(
            node.kind(),
            "for_statement"
                | "while_statement"
                | "if_statement"
                | "subshell"
                | "compound_statement"
        ) {
            around += &cmd[node.child(0)?.byte_range()];
            around.push(' ');
            let mut cursor = node.walk();
            let inside = match node.child_by_field_name("body") {
                Some(body) if node.kind() == "for_statement" => body.named_child(0),
                _ => node
                    .named_children(&mut cursor)
                    .find(|c| c.kind() != "comment"),
            };
            node = inside?;
            continue;
        }
        node = match node.kind() {
            "program" | "list" | "pipeline" | "negated_command" => {
                let mut cursor = node.walk();
                node.named_children(&mut cursor)
                    .find(|c| c.kind() != "comment")?
            }
            "redirected_statement" => node.child_by_field_name("body")?,
            // `export`, `[`, or the name in `x=1`.
            "declaration_command" | "unset_command" | "test_command" | "variable_assignment" => {
                return Some(around + &cmd[node.child(0)?.byte_range()]);
            }
            "command" => break,
            _ => return None,
        };
    }
    let words: Vec<_> = words_of(node)
        .into_iter()
        .map(|w| Word::read(w, cmd))
        .collect();
    let mut words = &words[..];
    loop {
        let (first, args) = words.split_first()?;
        let name = first.fixed().filter(|s| !s.is_empty())?;
        // Allow a local wrapper to be added or removed. A query such as
        // `command -v ls` doesn't run ls.
        let base = match name.rsplit_once('/') {
            Some((dir, base)) if table::STANDARD_DIRS.contains(&dir) => base,
            _ => name,
        };
        if !matches!(
            base,
            "sudo" | "doas" | "env" | "command" | "builtin" | "time" | "nice" | "nohup"
        ) {
            return Some(around + name);
        }
        let at = table::wrapper(base)?.inner(args)?;
        for flag in &args[..at] {
            let flag = flag.fixed()?;
            if base == "command" && !matches!(flag, "-p" | "--") {
                return None;
            }
        }
        words = &args[at..];
    }
}

/// The words of the command that decides the exit code: the last one, not
/// counting those in a substitution. If that runs another program, as
/// `sudo` does, those of that one follow, and so on. A word that is not fixed
/// is empty.
pub(crate) fn last_command(cmd: &str) -> Option<Vec<Vec<String>>> {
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
        return Some(vec![vec!["test".into()]]);
    }
    let words: Vec<_> = words_of(last)
        .into_iter()
        .map(|w| Word::read(w, cmd))
        .collect();
    let mut layers = vec![];
    let mut words = &words[..];
    while let Some((first, args)) = words.split_first() {
        let text = |w: &Word| w.fixed().unwrap_or_default().to_owned();
        layers.push(words.iter().map(text).collect());
        let name = first.fixed().unwrap_or_default();
        let name = name.rsplit('/').next().unwrap_or_default();
        let Some(at) = table::wrapper(name).and_then(|w| w.inner(args)) else {
            break;
        };
        words = &args[at..];
    }
    Some(layers)
}

#[cfg(test)]
mod tests;
