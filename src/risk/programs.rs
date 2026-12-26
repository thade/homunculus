//! Which programs a command needs, to see if they are there before it is
//! shown. Only those that are sure to be needed as the machine is now: a
//! wrong "not found" costs the user a wait and their trust, and a program
//! this leaves out fails as it did before.

use tree_sitter::Node;

use super::word::Word;
use super::{MAX_DEPTH, fill, join, parse, table, words_of};
use crate::model::Proposal;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// As the command has it: a name, or a path from `/`.
    pub name: String,
    /// It is run with sudo, which may look in more places.
    pub root: bool,
    /// The shell itself runs it, so it can be a function or an alias.
    pub direct: bool,
}

/// Those that run another program and leave the names of programs alone.
/// Not `ssh` or `chroot`, where it is another system's.
#[rustfmt::skip]
const RUNNERS: &[&str] = &[
    "sudo", "doas", "env", "nohup", "nice", "ionice", "timeout", "gtimeout", "stdbuf",
    "gstdbuf", "watch", "caffeinate", "setsid", "flock", "exec", "strace", "unbuffer",
    "command", "builtin", "time", "noglob", "nocorrect",
];

/// What stands after `||` when it is not another way to do the same.
#[rustfmt::skip]
const NO_OTHER_WAY: &[&str] = &[
    "echo", "printf", "exit", "return", "true", "false", ":", "break", "continue", "rm", "kill",
];

pub fn needed(p: &Proposal) -> Vec<Program> {
    let mut once: Vec<Program> = vec![];
    for program in Search::of(p).found {
        if !once.contains(&program) {
            once.push(program);
        }
    }
    once
}

/// Whether all this does, in the end, is to install something.
pub fn installs(p: &Proposal) -> bool {
    let search = Search::of(p);
    search.installs && !search.more
}

#[derive(Default)]
struct Search {
    found: Vec<Program>,
    /// Names that the command has in other places. `command -v jq && jq .`
    /// and `curl -o bin/jq …; jq .` see to it themselves that there is one.
    mentioned: Vec<String>,
    /// From here on there may be programs that are not there now.
    ended: bool,
    /// That is since it installs something.
    installs: bool,
    /// It goes on after that.
    more: bool,
    root: bool,
    /// Another program runs what is being read.
    indirect: bool,
    depth: usize,
}

impl Search {
    fn of(p: &Proposal) -> Self {
        let mut search = Self::default();
        // A variable: what is in a gap is not known either.
        search.code(&fill(&p.command, &p.placeholders, false, "$x"));
        search
    }

    fn code(&mut self, src: &str) {
        // Only one side of a test for the system is meant for this one.
        if ["uname", "OSTYPE"].iter().any(|os| src.contains(os)) {
            self.ended = true;
        }
        match parse(src) {
            Some(tree) if !tree.root_node().has_error() => self.node(tree.root_node(), src),
            _ => self.ended = true,
        }
    }

    fn node(&mut self, n: Node, src: &str) {
        if self.depth > MAX_DEPTH {
            self.ended = true;
            return;
        }
        self.depth += 1;
        let name = || Some(&src[n.child_by_field_name("name")?.byte_range()]);
        match n.kind() {
            "function_definition" => self.mentioned.extend(name().map(str::to_owned)),
            "variable_assignment" if matches!(name(), Some("PATH" | "path")) => self.ended = true,
            "command" => {
                let words = words_of(n);
                let words: Vec<_> = words.into_iter().map(|w| Word::read(w, src)).collect();
                let assigned = (0..n.child_count())
                    .filter_map(|i| n.child(i))
                    .filter(|c| c.kind() == "variable_assignment");
                for a in assigned {
                    self.node(a, src);
                }
                self.command(&words);
            }
            _ => {}
        }
        let before = self.found.len();
        let mut other_way = None;
        for c in (0..n.child_count()).filter_map(|i| n.child(i)) {
            self.node(c, src);
            if n.kind() == "list" && c.kind() == "||" {
                other_way = Some(self.found.len());
            }
        }
        // `open x || xdg-open x` works with either.
        if let Some(from) = other_way
            && self.found[from.min(self.found.len())..]
                .iter()
                .any(|p| !NO_OTHER_WAY.contains(&p.name.as_str()))
        {
            self.found.truncate(before);
        }
        self.depth -= 1;
    }

    fn mention(&mut self, words: &[Word]) {
        let names = words.iter().filter_map(Word::fixed);
        self.mentioned
            .extend(names.map(|w| base(w).to_owned()).filter(|w| !w.is_empty()));
    }

    fn command(&mut self, words: &[Word]) {
        let Some((first, args)) = words.split_first() else {
            return;
        };
        self.more |= self.installs;
        let Some(path) = first.fixed() else {
            return self.mention(args);
        };
        self.add(path);
        let name = base(path);
        if name == "eval" && args.iter().all(|w| w.fixed().is_some()) {
            self.inner(|s| s.code(&join(args)));
        } else if matches!(name, "eval" | "source" | ".") {
            self.ended = true;
        } else if matches!(name, "sh" | "bash" | "dash") {
            match table::shell_code(args) {
                table::Code::At(i) if args[i].fixed().is_some() => {
                    self.inner(|s| {
                        s.indirect = true;
                        s.code(&args[i].text);
                    });
                }
                // A script, which can do anything.
                _ => self.ended = true,
            }
        } else if matches!(name, "find" | "fd" | "fdfind") {
            self.found_by(name, args);
        } else if name == "xargs" {
            match table::xargs(args) {
                Some(x) => self.inner(|s| {
                    s.indirect = true;
                    s.command(&args[x.program..]);
                }),
                None => self.mention(args),
            }
        } else if RUNNERS.contains(&name) {
            self.run_by(name, args);
        } else {
            self.mention(args);
            if adds_programs(name, args) {
                self.installs = true;
                self.more = false;
                self.ended = true;
            }
        }
    }

    /// The program in the arguments of another.
    fn run_by(&mut self, name: &str, args: &[Word]) {
        let at = table::wrapper(name).and_then(|w| w.inner(args));
        let Some((own, inner)) = at.map(|at| args.split_at(at)) else {
            return self.mention(args);
        };
        // `command -v x` only asks, and in `sudo --user me x` hm cannot tell
        // which word is the program.
        let unclear = own.iter().any(|w| {
            let text = w.text.as_str();
            w.fixed().is_none()
                || text.starts_with("PATH=")
                || (text.starts_with("--") && text.len() > 2 && !text.contains('='))
                || (name == "command" && text.contains(['v', 'V']))
        });
        if unclear {
            return self.mention(args);
        }
        self.mention(own);
        self.inner(|s| {
            s.root |= matches!(name, "sudo" | "doas");
            s.indirect |= !matches!(name, "time" | "noglob" | "nocorrect");
            match inner[0].fixed() {
                Some(line) if line.contains(char::is_whitespace) => s.code(&join(inner)),
                _ => s.command(inner),
            }
        });
    }

    /// `find … -exec`, `fd -x`.
    fn found_by(&mut self, name: &str, args: &[Word]) {
        let is = |w: &Word, list: &[&str]| w.fixed().is_some_and(|t| list.contains(&t));
        let execs: &[&str] = match name {
            "find" => &["-exec", "-execdir", "-ok", "-okdir"],
            _ => &["-x", "-X", "--exec", "--exec-batch"],
        };
        let mut rest = args;
        while let Some(at) = rest.iter().position(|w| is(w, execs)) {
            self.mention(&rest[..at]);
            rest = &rest[at + 1..];
            let end = rest.iter().position(|w| is(w, &[";", "+"]));
            let (inner, after) = rest.split_at(end.unwrap_or(rest.len()));
            self.inner(|s| {
                s.indirect = true;
                s.command(inner);
            });
            rest = after;
        }
        self.mention(rest);
    }

    fn inner(&mut self, read: impl FnOnce(&mut Self)) {
        if self.depth > MAX_DEPTH {
            self.ended = true;
            return;
        }
        let (root, indirect) = (self.root, self.indirect);
        self.depth += 1;
        read(self);
        self.depth -= 1;
        (self.root, self.indirect) = (root, indirect);
    }

    fn add(&mut self, path: &str) {
        let plain = |c: char| c.is_alphanumeric() || "_-.+/@[:".contains(c);
        let program = Program {
            name: path.to_owned(),
            root: self.root,
            direct: !self.indirect,
        };
        // One in this folder may well be made by the command itself.
        let relative = path.contains('/') && !path.starts_with('/');
        if self.ended
            || path.is_empty()
            || path.starts_with('-')
            || !path.chars().all(plain)
            || relative
            || self.mentioned.iter().any(|m| m == base(path))
        {
            return;
        }
        self.found.push(program);
    }
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `brew install`, `sudo pacman -S`, `python3 -m pip install`.
fn adds_programs(name: &str, args: &[Word]) -> bool {
    let has = |list: &[&str]| args.iter().any(|w| list.contains(&w.text.as_str()));
    match name {
        "install" => true,
        "pacman" | "yay" | "paru" => args.iter().any(|w| w.text.starts_with("-S")),
        "apk" | "npm" | "pnpm" | "yarn" | "bun" | "uv" => has(&["install", "add", "i"]),
        _ => has(&["install"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposal(cmd: &str, gaps: &[&str]) -> Proposal {
        Proposal {
            command: cmd.into(),
            explanation: String::new(),
            warnings: vec![],
            placeholders: gaps.iter().map(|g| (*g).to_owned()).collect(),
        }
    }

    fn names(cmd: &str) -> Vec<String> {
        let found = needed(&proposal(cmd, &[]));
        found.into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn every_program_that_runs_is_needed() {
        for (cmd, want) in [
            ("ls", "ls"),
            ("du -sh * | sort -h", "du sort"),
            ("a && b; c & d\ne", "a b c d e"),
            ("echo $(a \"$(b)\") <(c)", "echo a b c"),
            ("for f in *; do a \"$f\"; done", "a"),
            ("if a; then b; else c; fi", "a b c"),
            ("x=$(a) b", "a b"),
            ("a > out 2>&1", "a"),
            ("find . -name '*.x' -exec a {} \\; -exec b {} +", "find a b"),
            ("fd -e x -x a", "fd a"),
            ("find . -print0 | xargs -0 -n1 a", "find xargs a"),
            ("find . -exec sh -c 'a \"$1\" | b' _ {} \\;", "find sh a b"),
            ("sudo -u me a", "sudo a"),
            ("sudo -n env X=1 nice -n 5 a", "sudo env nice a"),
            ("timeout 5 a", "timeout a"),
            ("watch -n 1 'a | b'", "watch a b"),
            ("time a", "time a"),
            ("bash -c 'a; b'", "bash a b"),
            ("eval 'a b'", "eval a"),
            ("/opt/x/bin/a", "/opt/x/bin/a"),
            ("a x || echo failed", "a echo"),
            ("a x || { echo failed; exit 1; }", "a echo exit"),
            ("a <<'E' | b\ntext\nE", "a b"),
        ] {
            assert_eq!(names(cmd).join(" "), want, "{cmd}");
        }
        let found = needed(&proposal("sudo a; b", &[]));
        let root: Vec<_> = found.iter().map(|p| p.root).collect();
        assert_eq!(root, [false, true, false]);
        let found = needed(&proposal(
            "time a; xargs b; env c; eval d; bash -c e; f",
            &[],
        ));
        let direct = found.iter().filter(|p| p.direct).map(|p| p.name.as_str());
        assert_eq!(
            direct.collect::<Vec<_>>(),
            ["time", "a", "xargs", "env", "eval", "d", "bash", "f"]
        );
    }

    #[test]
    fn what_may_be_there_in_time_or_is_not_sure_to_run_is_left_out() {
        for (cmd, want) in [
            // It looks for itself.
            ("command -v a && a x", "command"),
            (
                "if command -v a >/dev/null; then a; else b; fi",
                "command b",
            ),
            ("which a; a", "which"),
            ("case $(uname) in Darwin) a ;; *) b ;; esac", ""),
            ("[[ $OSTYPE == darwin* ]] && a || b", ""),
            ("a x || b x", ""),
            ("b; a x || b x", "b"),
            ("a 2>/dev/null || b || echo neither", "echo"),
            // It is put there first.
            ("brew install a && a x", "brew"),
            ("brew install ripgrep && rg x", "brew"),
            ("brew list a || brew install a; b", ""),
            ("sudo apt-get install -y x; y", "sudo apt-get"),
            ("sudo pacman -S x && y", "sudo pacman"),
            (
                "curl -Lo /usr/local/bin/a u; chmod +x /usr/local/bin/a; a",
                "curl chmod",
            ),
            ("source ./env; a", "source"),
            ("curl u | sh; a", "curl sh"),
            ("eval \"$(brew shellenv)\"; a", "eval"),
            ("PATH=$PWD/bin:$PATH a", ""),
            ("export PATH=x; a", ""),
            ("env PATH=x a", "env"),
            ("a() { b; }; a", "b"),
            // Not known, or not here.
            ("$x y; \"$HOME/bin/a\"", ""),
            ("./a; bin/b; ~/c", ""),
            ("ssh host a", "ssh"),
            ("docker run x a", "docker"),
            ("sudo --user me a", "sudo"),
            ("ls (", ""),
        ] {
            assert_eq!(names(cmd).join(" "), want, "{cmd}");
        }
        let gap = |cmd, gap| needed(&proposal(cmd, &[gap])).len();
        assert_eq!(gap("<program> --version", "program"), 0);
        assert_eq!(gap("ls <dir> | wc", "dir"), 2);
    }

    #[test]
    fn a_command_that_only_installs() {
        let installs = |cmd| installs(&proposal(cmd, &[]));
        for cmd in [
            "brew install a",
            "sudo apt update && sudo apt install -y a",
            "npm i -g a",
        ] {
            assert!(installs(cmd), "{cmd}");
        }
        for cmd in ["brew install a && a x", "a", "brew list"] {
            assert!(!installs(cmd), "{cmd}");
        }
    }

    #[test]
    fn a_deep_command_does_not_overflow_the_stack() {
        names(&format!("{}a{}", "$(".repeat(5000), ")".repeat(5000)));
        names(&"sudo ".repeat(5000));
    }
}
