//! What an exit code other than zero says: whether it is a failure at all,
//! and what it means in words.

use crate::risk;

/// Programs whose exit code answers a question: `grep` says 1 when nothing
/// matches, and `find` when it could not look into some folder.
#[rustfmt::skip]
const ANSWERS: &[(&str, i32)] = &[
    ("grep", 1), ("egrep", 1), ("fgrep", 1), ("zgrep", 1), ("rg", 1), ("ag", 1), ("ack", 1),
    ("diff", 1), ("cmp", 1), ("test", 1), ("[", 1), ("expr", 1), ("find", 1), ("fd", 1),
    ("fdfind", 1), ("which", 1), ("type", 1), ("pgrep", 1), ("pkill", 1), ("pidof", 1),
    ("lsof", 1), ("fzf", 1), ("nc", 1), ("timeout", 124), ("gtimeout", 124), ("systemctl", 3),
];

/// The same for `git diff --exit-code` and its like.
const GIT_ANSWERS: &[&str] = &["diff", "grep", "merge-base", "show-ref", "check-ignore"];

/// Programs that run the one named after their options.
const WRAPPERS: &[&str] = &[
    "sudo",
    "time",
    "xargs",
    "env",
    "nice",
    "command",
    "nohup",
    "caffeinate",
];

/// Whether to offer a fix. Not for an answer, nor for a command that the user
/// or the reader of its output stopped. A wrong guess costs a keypress one
/// way, and typing `hm --fix` the other.
pub fn worth_asking(cmd: &str, code: i32) -> bool {
    if matches!(code, 0 | 130 | 131 | 141) {
        return false;
    }
    let words = risk::last_command(cmd).unwrap_or_default();
    let names: Vec<&str> = words
        .iter()
        .map(|w| w.rsplit('/').next().unwrap_or_default())
        .collect();
    let mut at = 0;
    if names.first().is_some_and(|n| WRAPPERS.contains(n)) {
        if names[0] == "command" && names.get(1).is_some_and(|w| w.starts_with(['-'])) {
            return code != 1;
        }
        // xargs has a code of its own for a program that says 1.
        at = 1;
    }
    let answers = |name: &str, rest: &[&str]| {
        let code = if names[0] == "xargs" && code == 123 {
            1
        } else {
            code
        };
        ANSWERS.contains(&(name, code))
            || (name == "git" && code == 1 && rest.iter().any(|w| GIT_ANSWERS.contains(w)))
    };
    let candidates = if at == 0 {
        names.len().min(1)
    } else {
        names.len()
    };
    !(at..candidates).any(|i| answers(names[i], &names[i + 1..]))
}

/// The code, and what it means where that is the same for every program.
pub fn describe(code: i32) -> String {
    let means = match code {
        126 => "found, but could not be run",
        127 => "command not found",
        _ => match code - 128 {
            libc::SIGINT => "stopped with Ctrl-C",
            libc::SIGKILL => "killed",
            libc::SIGTERM => "told to stop",
            libc::SIGSEGV | libc::SIGBUS | libc::SIGABRT => "crashed",
            _ => return format!("exit {code}"),
        },
    };
    format!("exit {code}: {means}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_not_a_failure() {
        for (cmd, code) in [
            ("ls", 0),
            ("sleep 9", 130),
            ("yes | head -1", 141),
            ("grep x f", 1),
            ("ls | grep x", 1),
            ("cat f && /usr/bin/grep x f", 1),
            ("for f in *; do grep x \"$f\"; done", 1),
            ("find / -name x", 1),
            ("find . -print0 | xargs -0 grep x", 123),
            ("find . -print0 | xargs -0 grep x", 1),
            ("sudo find /root", 1),
            ("diff a b", 1),
            ("command -v x", 1),
            ("[ -e x ]", 1),
            ("[[ -e x ]]", 1),
            ("git diff --exit-code", 1),
            ("timeout 5 make", 124),
        ] {
            assert!(!worth_asking(cmd, code), "{cmd} {code}");
        }
    }

    #[test]
    fn the_rest_are() {
        for (cmd, code) in [
            ("grep x nofile", 2),
            ("grep x f | nosuch", 127),
            ("make", 2),
            ("make $(grep x f)", 1),
            ("rm x", 1),
            ("rm grep", 1),
            ("grep x f && make", 2),
            ("find . | xargs rm", 1),
            ("git push", 1),
            ("timeout 5 make", 2),
            ("x", 137),
            ("sudo", 1),
            ("\"unclosed", 2),
            ("", 1),
        ] {
            assert!(worth_asking(cmd, code), "{cmd} {code}");
        }
    }

    #[test]
    fn codes_in_words() {
        assert_eq!(describe(1), "exit 1");
        assert_eq!(describe(127), "exit 127: command not found");
        assert_eq!(describe(137), "exit 137: killed");
        assert_eq!(describe(200), "exit 200");
    }
}
