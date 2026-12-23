//! The shell hook's side of the binary. The function in `hook.zsh` runs hm
//! with a pipe on a file descriptor and names it in `HM_HOOK_FD`; the decision
//! goes there instead of being acted on here, so the command runs in the
//! user's own shell session and lands in its history.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{FromRawFd, RawFd};

/// What `hm --init zsh` prints.
pub const ZSH: &str = include_str!("hook.zsh");

/// What the shell is to do with a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Run it with bash, the syntax it is written in.
    Run,
    /// Run it in the shell itself, since that is what it changes.
    Shell,
    /// Leave it at the prompt for the user.
    Prompt,
}

impl Action {
    /// How to run a command the user has confirmed.
    pub fn to_run(cmd: &str) -> Self {
        if changes_shell(cmd) {
            Self::Shell
        } else {
            Self::Run
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Shell => "shell",
            Self::Prompt => "prompt",
        }
    }
}

pub struct Hook {
    out: File,
}

impl Hook {
    /// `None` without the hook, or when the descriptor it names is not open.
    pub fn from_env() -> Option<Self> {
        let fd: RawFd = std::env::var("HM_HOOK_FD").ok()?.parse().ok()?;
        if fd < 3 {
            return None;
        }
        // SAFETY: fcntl reports a descriptor that is not open rather than
        // misusing it, and nothing else in the process knows about this one.
        // Close-on-exec, or a clipboard tool that stays in the background
        // would hold the pipe open and the shell would wait for it.
        unsafe {
            if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) == -1 {
                return None;
            }
            Some(Self {
                out: File::from_raw_fd(fd),
            })
        }
    }

    /// Hands the command over. The shell acts on it once hm has exited.
    pub fn send(mut self, action: Action, cmd: &str) -> io::Result<()> {
        write_decision(&mut self.out, action, cmd)
    }
}

/// A line with the action, then the command as it is, line breaks included.
fn write_decision(out: &mut dyn Write, action: Action, cmd: &str) -> io::Result<()> {
    // A NUL ends an argument: the shell would run less than was shown.
    if cmd.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the command has a NUL character in it",
        ));
    }
    write!(out, "{}\n{cmd}", action.name())
}

/// Commands whose effect is on the shell that runs them, or that read
/// something only it has, such as its jobs and history. The last few are
/// functions that version managers define there.
#[rustfmt::skip]
const SHELL_STATE: &[&str] = &[
    "cd", "pushd", "popd", "export", "unset", "source", ".", "alias", "unalias", "umask",
    "ulimit", "hash", "rehash", "history", "fc", "jobs", "fg", "bg", "disown", "setopt",
    "unsetopt", "bindkey", "autoload", "nvm", "conda", "mamba", "deactivate", "rvm", "sdk",
];

/// Commands that make a script of it: `cd x || exit 1` or `set -e` at the
/// user's prompt would close their terminal.
const SCRIPT_ONLY: &[&str] = &["exit", "return", "logout", "set", "shopt", "trap", "exec"];

/// Whether a command is meant for the user's own shell. A reading of its
/// words, not a parse (that comes with the risk tiers), and nothing depends on
/// it for safety: a wrong yes runs the command as if typed, a wrong no runs it
/// in a shell that then exits.
pub fn changes_shell(cmd: &str) -> bool {
    // A here-document's lines would be read as commands.
    if cmd.replace("<<<", "").contains("<<") {
        return false;
    }
    let Commands { names, assigns } = commands(cmd);
    let has = |list: &[&str]| names.iter().any(|n| list.contains(&n.as_str()));
    if names.is_empty() {
        return assigns;
    }
    has(SHELL_STATE) && !has(SCRIPT_ONLY)
}

/// The command names outside any subshell or substitution, whose effects do
/// not reach the shell around them, and whether a variable is assigned.
#[derive(Default)]
struct Commands {
    names: Vec<String>,
    assigns: bool,
}

/// Words a command name may follow.
const PREFIXES: &[&str] = &[
    "if", "then", "elif", "else", "while", "until", "do", "{", "!", "time", "command", "builtin",
];

fn commands(cmd: &str) -> Commands {
    let mut found = Commands::default();
    let mut word = String::new();
    let mut depth = 0usize;
    let mut backtick = false;
    // Whether the next word is a command name.
    let mut start = true;
    let mut chars = cmd.chars().peekable();
    let mut previous = ' ';

    let mut end_word = |word: &mut String, start: &mut bool, depth: usize| {
        let word = std::mem::take(word);
        if word.is_empty() || !*start || PREFIXES.contains(&word.as_str()) {
            return;
        }
        if is_assignment(&word) {
            found.assigns |= depth == 0;
            return;
        }
        *start = false;
        if depth == 0 {
            found.names.push(word);
        }
    };

    while let Some(c) = chars.next() {
        match c {
            '\\' => word.extend(chars.next().filter(|&n| n != '\n')),
            '\'' => word.extend(chars.by_ref().take_while(|&q| q != '\'')),
            '"' => {
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => word.extend(chars.next()),
                        _ => word.push(q),
                    }
                }
            }
            '#' if word.is_empty() => while chars.next_if(|&n| n != '\n').is_some() {},
            // Part of a redirection: 2>&1, &>file.
            '&' if previous == '>' || chars.peek() == Some(&'>') => word.push(c),
            '\n' | ';' | '&' | '|' => {
                end_word(&mut word, &mut start, depth);
                start = true;
            }
            '(' => {
                // `x=$(…)`: the word so far is still an assignment.
                end_word(&mut word, &mut start, depth);
                depth += 1;
                start = true;
            }
            ')' => {
                end_word(&mut word, &mut start, depth);
                depth = depth.saturating_sub(1);
                start = false;
            }
            '`' => {
                end_word(&mut word, &mut start, depth);
                depth = if backtick {
                    depth.saturating_sub(1)
                } else {
                    depth + 1
                };
                backtick = !backtick;
                start = backtick;
            }
            c if c.is_whitespace() => end_word(&mut word, &mut start, depth),
            c => word.push(c),
        }
        previous = c;
    }
    end_word(&mut word, &mut start, depth);
    found
}

/// `NAME=…` or `NAME+=…`.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        let name = name.strip_suffix('+').unwrap_or(name);
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_for_the_users_own_shell() {
        for cmd in [
            "cd ~/Downloads",
            "cd ~/Downloads && pwd && ls -la",
            "cd \"$(git rev-parse --show-toplevel)\"",
            "mkdir -p new && cd new",
            "ls; cd /tmp",
            "ls\ncd /tmp",
            "export FOO=bar",
            "FOO=bar",
            "FOO=$(date +%s)",
            "FOO=1 BAR=2",
            "source .venv/bin/activate",
            ". ./env.sh",
            "alias ll='ls -l'",
            "history | tail -20",
            "if [ -d x ]; then cd x; fi",
            "nvm use 20",
            "make 2>&1 | tee log; cd out",
        ] {
            assert!(changes_shell(cmd), "{cmd}");
        }
    }

    #[test]
    fn commands_that_run_anywhere() {
        for cmd in [
            "ls -la",
            "echo cd",
            "echo 'x; cd /tmp'",
            "echo \"a && export B=1\"",
            "echo a \\; cd",
            "ls # then cd somewhere",
            "man cd",
            "(cd build && make)",
            "for d in */; do (cd \"$d\" && git pull); done",
            "x=`cd /tmp; pwd`; echo $x",
            "FOO=bar make",
            "pids=$(lsof -ti tcp:3000); if [ -n \"$pids\" ]; then kill $pids; fi",
            "find . -name '*.log' -exec rm {} +",
            "cat > env.sh <<'EOF'\nexport A=1\nEOF",
            "",
        ] {
            assert!(!changes_shell(cmd), "{cmd}");
        }
    }

    #[test]
    fn a_script_never_runs_at_the_prompt() {
        for cmd in [
            "cd build || exit 1; make",
            "set -euo pipefail; cd build; make",
            "trap 'rm -f x' EXIT; cd /tmp",
            "cd /tmp; exec bash",
        ] {
            assert!(!changes_shell(cmd), "{cmd}");
        }
        // Inside a subshell it ends only that.
        assert!(changes_shell("(set -e; make); cd out"));
    }

    #[test]
    fn a_decision_is_the_action_then_the_exact_command() {
        let sent = |action, cmd: &str| {
            let mut out = Vec::new();
            write_decision(&mut out, action, cmd).map(|()| String::from_utf8(out).unwrap())
        };
        assert_eq!(
            sent(Action::Run, "for f in *; do\n  echo \"$f\"\ndone").unwrap(),
            "run\nfor f in *; do\n  echo \"$f\"\ndone"
        );
        assert_eq!(sent(Action::Prompt, "ls").unwrap(), "prompt\nls");
        assert_eq!(sent(Action::to_run("cd /"), "cd /").unwrap(), "shell\ncd /");
        assert!(sent(Action::Run, "ls \0 rm").is_err());
    }
}
