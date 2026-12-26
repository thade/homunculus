//! The shell hook's side of the binary. The function in `hook.zsh` or
//! `hook.bash` runs hm with a pipe on a file descriptor and names it in `HM_HOOK_FD`; the decision
//! goes there instead of being acted on here, so the command runs in the
//! user's own shell session and lands in its history.

use std::fs::File;
use std::io::{self, Write};
use std::ops::Range;
use std::os::fd::{FromRawFd, RawFd};

use crate::installed;
use crate::model::{Proposal, Tier};
use crate::names::Names;
use crate::risk::{self, Risk};
use crate::zsh;

/// What `hm --init zsh` prints.
pub const ZSH: &str = include_str!("hook.zsh");

/// What `hm --init bash` prints: without the comments, which `eval` takes for
/// commands in a shell that has `interactive_comments` off.
pub fn bash() -> String {
    include_str!("hook.bash")
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(|line| [line, "\n"])
        .collect()
}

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
    pub fn to_run(cmd: &str, to: Route) -> Self {
        if changes_shell(cmd) || uses_own(cmd, to) {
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
    pub zsh: bool,
    /// It can be told where a gap is. One from before that, in a shell that is
    /// still open, takes the first line to be only the action and the step.
    gaps: bool,
}

/// Prompt reports also name the shell, but have no decision pipe. Assume
/// the stricter shell for an older hook that doesn't say.
pub fn is_zsh() -> bool {
    std::env::var("HM_HOOK_SHELL").as_deref() != Ok("bash")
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
                zsh: is_zsh(),
                gaps: std::env::var_os("HM_HOOK_GAPS").is_some(),
            })
        }
    }

    /// Hands the command over. The shell acts on it once hm has exited, and
    /// reports how `step` ended if there is one.
    pub fn send(mut self, action: Action, step: Option<&str>, cmd: &str) -> io::Result<()> {
        write_decision(&mut self.out, action, None, step, cmd)
    }

    /// Leaves it at the prompt, with the cursor at `gap` if there is one.
    pub fn leave(
        mut self,
        gap: Option<Range<usize>>,
        step: Option<&str>,
        cmd: &str,
    ) -> io::Result<()> {
        let gap = gap.filter(|_| self.gaps);
        write_decision(&mut self.out, Action::Prompt, gap, step, cmd)
    }
}

/// Why no shell can be given this, hook or not.
pub fn cannot_run(cmd: &str) -> Option<&'static str> {
    // A NUL ends an argument: the shell would run less than was shown.
    if cmd.contains('\0') {
        return Some("the command has a NUL character in it");
    }
    // The shell takes the line breaks off the end of what it is sent, so the
    // line with the action would be all there is, and be run as the command.
    cmd.trim().is_empty().then_some("the command is empty")
}

/// A line with the action and the step, then the command as it is, line
/// breaks included. The action has the ends of the gap after it: `prompt:5:10`.
fn write_decision(
    out: &mut dyn Write,
    action: Action,
    gap: Option<Range<usize>>,
    step: Option<&str>,
    cmd: &str,
) -> io::Result<()> {
    if let Some(why) = cannot_run(cmd) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    }
    let step = step.map(|s| format!(" {s}")).unwrap_or_default();
    let gap = gap.map(|g| format!(":{}:{}", g.start, g.end));
    let gap = gap.unwrap_or_default();
    write!(out, "{}{gap}{step}\n{cmd}", action.name())
}

/// Commands whose effect is on the shell that runs them, or that read
/// something only it has, such as its jobs and history. The last few are
/// functions that version managers define there.
#[rustfmt::skip]
const SHELL_STATE: &[&str] = &[
    "cd", "pushd", "popd", "export", "unset", "source", ".", "alias", "unalias", "umask",
    "ulimit", "eval", "hash", "rehash", "history", "fc", "jobs", "fg", "bg", "disown", "setopt",
    "unsetopt", "bindkey", "autoload", "nvm", "conda", "mamba", "deactivate", "rvm", "sdk",
];

/// Commands that make a script of it: `cd x || exit 1` or `set -e` at the
/// user's prompt would close their terminal.
const SCRIPT_ONLY: &[&str] = &["exit", "return", "logout", "set", "shopt", "trap", "exec"];

/// What a command goes to from the menu.
#[derive(Debug, Clone, Copy, Default)]
pub struct Route<'a> {
    /// The user's shell is zsh, and there is a hook in it.
    pub zsh: bool,
    /// Whatever it is, it is left at the prompt for the user to enter.
    pub to_prompt: bool,
    /// The aliases and functions there, if the hook sent them.
    pub names: Option<&'a Names>,
}

/// The risk of a proposal. It is rated as bash reads it, and bash is what runs
/// it, but for one that is about the shell itself or is left at the prompt:
/// that is entered as it is, and there it means what the user's shell makes of
/// it. One that hm enters has to be plainly the same in zsh. One that the user
/// does is held to less, or every glob would need a `y`.
pub fn rate(p: &Proposal, to: Route) -> Risk {
    let risk = risk::of(p);
    if !for_users_shell(&p.command, to) {
        return risk;
    }
    let cmd = &p.command;
    let differs = if to.to_prompt {
        zsh::may_do_more(cmd)
    } else {
        !same_in_zsh(cmd)
    };
    let filled = risk::filled(p);
    in_shell(risk, &filled, filled != *cmd, differs, to)
}

/// The tier of a line that was entered at the prompt of the user's shell. A
/// follow-up goes by this, so it says what the line does and not how sure hm
/// is of it.
pub fn prompt_tier(cmd: &str, to: Route) -> Tier {
    in_shell(risk::assess(cmd), cmd, false, zsh::may_do_more(cmd), to).tier
}

/// `differs` is whether zsh may read the line in its own way. What an alias
/// stands for is the user's own zsh, and held to less.
fn in_shell(risk: Risk, line: &str, gaps: bool, differs: bool, to: Route) -> Risk {
    let (mut risk, full) = match to.names {
        Some(names) => names.rate(risk, line, gaps),
        None => (risk, None),
    };
    let differs = differs || full.is_some_and(|full| zsh::may_do_more(&full));
    if to.zsh && risk.tier == Tier::Read && differs {
        risk.raise(
            Tier::WriteWide,
            "runs in zsh, which may not read it as hm did",
        );
    }
    risk
}

/// Whether zsh is sure to read a command as bash does: it is made of plain
/// words, in quotes or not, and what joins them. Of the rest, zsh has its own
/// reading of `$a[i]`, `"$a:h"`, globs, `path=x` and `=ls`, and its
/// `printf %d` calculates with an argument like `a[$(x)]`, even in quotes.
fn same_in_zsh(cmd: &str) -> bool {
    cmd.split([' ', '\t', '\n', ';', '&', '|']).all(|word| {
        let word = if word.starts_with("--") {
            word.replacen('=', "", 1)
        } else {
            word.to_owned()
        };
        word.chars()
            .all(|c| c.is_alphanumeric() || "_-./~:,@+'\"\\".contains(c))
    })
}

/// Whether the user's own shell is what the command goes to, with their aliases
/// and functions.
pub fn for_users_shell(cmd: &str, to: Route) -> bool {
    to.to_prompt || changes_shell(cmd) || uses_own(cmd, to)
}

/// Whether a command runs an alias or a function of the user's that bash could
/// not. A script would close their terminal, so that stays with bash.
fn uses_own(cmd: &str, to: Route) -> bool {
    let script = || {
        risk::outer(cmd).is_none_or(|o| o.names.iter().any(|n| SCRIPT_ONLY.contains(&n.as_str())))
    };
    to.names
        .is_some_and(|names| installed::needs_own(cmd, names) && !script())
}

/// Whether a program is the shell's own, or a function that is defined there.
pub fn acts_on_shell(name: &str) -> bool {
    SHELL_STATE.contains(&name)
}

/// Whether a command is meant for the user's own shell. A wrong yes runs it as
/// if typed, and `rate` takes that into account; a wrong no runs it in a shell
/// that then exits.
pub fn changes_shell(cmd: &str) -> bool {
    let Some(outer) = risk::outer(cmd) else {
        return false;
    };
    let has = |list: &[&str]| outer.names.iter().any(|n| list.contains(&n.as_str()));
    if outer.names.is_empty() {
        return outer.assigns;
    }
    has(SHELL_STATE) && !has(SCRIPT_ONLY)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZSH: Route = Route {
        zsh: true,
        to_prompt: true,
        names: None,
    };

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
            "command cd /tmp",
            "eval \"$(ssh-agent -s)\"",
            "eval \"$(brew shellenv)\"",
            "eval 'cd /tmp'",
            "eval FOO=1",
            "declare -x FOO=1",
            "typeset FOO=1",
            "readonly X=1",
            "cd /tmp # and look around",
        ] {
            assert!(changes_shell(cmd), "{cmd}");
        }
    }

    #[test]
    fn what_zsh_would_read_its_own_way_is_not_read_only() {
        let rate = |cmd: &str, zsh| {
            let p = Proposal {
                command: cmd.into(),
                explanation: String::new(),
                warnings: vec![],
                placeholders: vec![],
            };
            let to_prompt = false;
            super::rate(
                &p,
                Route {
                    zsh,
                    to_prompt,
                    names: None,
                },
            )
            .tier
        };
        for cmd in [
            "cd ~/Downloads",
            "cd ~/src && ls -la --color=auto | head -n 5",
            "cd '/My Files'; pwd",
            "cd My\\ Files || ls",
            "history | tail -20",
        ] {
            assert_eq!(rate(cmd, true), Tier::Read, "{cmd}");
        }
        for cmd in [
            "cd . ; arr=(1 2); i='arr[$(touch x)]'; echo \"$arr[$i]\"",
            "cd . ; printf %d 'a[$(touch x)]'",
            "cd . ; test 'a[$(touch x)]' = 1",
            "cd . ; echo *(e:'touch x':)",
            "cd . ; echo \"$x:h\"",
            "path=.",
            "cd . && ls=1",
            "cd --;ls=1",
            "cd --;precmd_functions=reboot",
            "cd . --color=auto;path=.",
            "cd . --format==ls",
            "cd \"$(git rev-parse --show-toplevel)\"",
        ] {
            assert_eq!(rate(cmd, true), Tier::WriteWide, "{cmd}");
        }
        for cmd in [
            "i='arr[$(touch x)]'; echo \"$arr[$i]\"",
            "printf %d 'a[$(touch x)]'",
            "path=.",
            "rm x",
        ] {
            assert!(prompt_tier(cmd, ZSH) >= Tier::WriteWide, "{cmd}");
            let p = Proposal {
                command: cmd.into(),
                explanation: String::new(),
                warnings: vec![],
                placeholders: vec![],
            };
            let to_prompt = true;
            let at = |zsh| {
                super::rate(
                    &p,
                    Route {
                        zsh,
                        to_prompt,
                        names: None,
                    },
                )
                .tier
            };
            assert!(at(true) >= Tier::WriteWide, "{cmd}");
            assert_eq!(at(false), risk::assess(cmd).tier, "{cmd}");
        }
        for cmd in ["ls *.txt", "grep -c x \"$HOME/f\"", "ls 2>/dev/null"] {
            assert_eq!(prompt_tier(cmd, ZSH), Tier::Read, "{cmd}");
        }
        // bash runs these, or the whole of it.
        assert_eq!(rate("cd . ; echo \"$x\"", false), Tier::Read);
        assert_eq!(rate("x=1; echo \"$x\"", true), Tier::Read);
        // And one that is worse already keeps its own reasons.
        assert_eq!(rate("cd / && rm -rf *", true), Tier::Privileged);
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
            "declare() { cd /tmp; }",
            "declare -A seen; for f in *; do seen[$f]=1; done; echo ${#seen[@]}",
            "eval 'ls -la'",
            "eval 'cd \"unclosed'",
            "cd \"unclosed",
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
            "eval 'cd /tmp; exit'",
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
            write_decision(&mut out, action, None, None, cmd)
                .map(|()| String::from_utf8(out).unwrap())
        };
        assert_eq!(
            sent(Action::Run, "for f in *; do\n  echo \"$f\"\ndone").unwrap(),
            "run\nfor f in *; do\n  echo \"$f\"\ndone"
        );
        assert_eq!(sent(Action::Prompt, "ls").unwrap(), "prompt\nls");
        assert_eq!(
            sent(Action::to_run("cd /", Route::default()), "cd /").unwrap(),
            "shell\ncd /"
        );
        assert!(sent(Action::Run, "ls \0 rm").is_err());
        for blank in ["", " ", "\n", " \n\t\n"] {
            assert!(sent(Action::Run, blank).is_err(), "{blank:?}");
            assert!(sent(Action::Prompt, blank).is_err(), "{blank:?}");
        }
        let mut out = Vec::new();
        write_decision(&mut out, Action::Run, None, Some("5f"), "ls").unwrap();
        assert_eq!(out, b"run 5f\nls");
        out.clear();
        write_decision(
            &mut out,
            Action::Prompt,
            Some(5..10),
            Some("5f"),
            "kill <pid>",
        )
        .unwrap();
        assert_eq!(out, b"prompt:5:10 5f\nkill <pid>");
    }
}
