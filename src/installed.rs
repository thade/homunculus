//! Whether the programs in a command are there. The shell that will run it is
//! asked, as only that knows its builtins: the bash of macOS has no `mapfile`.

use std::io;
use std::process::{Command, Output, Stdio};

use crate::context;
use crate::hook::{self, Route};
use crate::model::Proposal;
use crate::names::Names;
use crate::risk::programs::{self, Program};

/// Prints those of its arguments that it would not know as a command. That
/// runs none of them.
const UNKNOWN: &str = r#"for n do command -v -- "$n" >/dev/null 2>&1 || printf '%s\n' "$n"; done"#;

/// Where root's programs are, which are often not on the user's `$PATH`.
const ROOT_PATH: &str = "/usr/local/sbin:/usr/sbin:/sbin";

/// The programs that the command needs and this machine does not have, as far
/// as hm can tell. None if no shell could be asked.
pub fn missing(p: &Proposal, to: Route) -> Vec<String> {
    let users = hook::for_users_shell(&p.command, to);
    let needed = programs::needed(p);
    // `nvm` and its like are functions of the user's shell. Without a list of
    // those it is taken to be there.
    let own = |p: &Program| match to.names {
        Some(names) => p.direct && names.has(&p.name),
        None => hook::acts_on_shell(&p.name),
    };
    let names: Vec<_> = needed
        .iter()
        .filter(|p| !users || !own(p))
        .map(|p| p.name.as_str())
        .collect();
    let mut missing: Vec<String> = vec![];
    for name in unknown(&names, users && to.zsh) {
        let root = needed.iter().any(|p| p.name == name && p.root);
        if (root && !context::installed(&[&name], ROOT_PATH.as_ref()).is_empty())
            || missing.contains(&name)
        {
            continue;
        }
        missing.push(name);
    }
    missing
}

/// Whether the command needs an alias or a function of the user's, where bash
/// has nothing of that name.
pub fn needs_own(cmd: &str, names: &Names) -> bool {
    let p = Proposal {
        command: cmd.into(),
        explanation: String::new(),
        warnings: vec![],
        placeholders: vec![],
    };
    let needed = programs::needed(&p);
    let own: Vec<_> = needed
        .iter()
        .filter(|p| p.direct && names.has(&p.name))
        .map(|p| p.name.as_str())
        .collect();
    !unknown(&own, false).is_empty()
}

/// Those of the names that a shell does not know as a command.
fn unknown(names: &[&str], zsh: bool) -> Vec<String> {
    if names.is_empty() {
        return vec![];
    }
    let shells: &[(&str, &[&str])] = if zsh {
        &[("zsh", &["-f"])]
    } else {
        // As `run` has it.
        &[("bash", &[]), ("sh", &[])]
    };
    let out = shells.iter().find_map(|(sh, args)| {
        let out = ask(sh, args, names);
        out.ok().filter(|out| out.status.success())
    });
    out.map(|out| {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default()
}

fn ask(shell: &str, args: &[&str], names: &[&str]) -> io::Result<Output> {
    Command::new(shell)
        .args(args)
        .args(["-c", UNKNOWN, "hm"])
        .args(names)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
}

/// `a`, `b` and `c`.
pub fn list(names: &[String]) -> String {
    let names: Vec<_> = names.iter().map(|n| format!("`{n}`")).collect();
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, others)) => format!("{} and {last}", others.join(", ")),
        None => String::new(),
    }
}

/// What to tell the user of a command that needs these all the same.
pub fn warning(names: &[String], p: &Proposal, to: Route) -> String {
    let what = list(names);
    let (was, it) = match names {
        [_] => ("was", "it is an alias or a function"),
        _ => ("were", "they are aliases or functions"),
    };
    if to.names.is_none() && hook::for_users_shell(&p.command, to) {
        format!("{what} {was} not found here: this works only if {it} of yours")
    } else {
        format!("{what} {was} not found here, so this is likely to fail")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing_in(cmd: &str, to: Route) -> String {
        let p = Proposal {
            command: cmd.into(),
            explanation: String::new(),
            warnings: vec![],
            placeholders: vec![],
        };
        missing(&p, to).join(" ")
    }

    #[test]
    fn only_what_the_shell_does_not_know_is_missing() {
        for (cmd, want) in [
            ("ls | sort; echo x; [ -d . ] && cd /", ""),
            (
                "ls | hm-no-such; hm-none x; hm-none y",
                "hm-no-such hm-none",
            ),
            ("/bin/ls; /no/such/ls", "/no/such/ls"),
            ("find . -exec hm-no-such {} +", "hm-no-such"),
            ("while read -r l; do printf %s \"$l\"; done", ""),
            ("sudo hm-no-such", "hm-no-such"),
        ] {
            let got = missing_in(cmd, Route::default());
            let got = got.trim_start_matches("sudo ");
            assert_eq!(got, want, "{cmd}");
        }
    }

    #[test]
    fn functions_of_the_users_shell_are_not_missing_there() {
        let prompt = Route {
            to_prompt: true,
            ..Route::default()
        };
        assert_eq!(missing_in("nvm use 20", Route::default()), "");
        assert_eq!(missing_in("nvm use 20", prompt), "");
        assert_eq!(missing_in("hm-no-such", prompt), "hm-no-such");
    }

    #[test]
    fn a_name_is_only_looked_up() {
        let mark = std::env::temp_dir().join(format!("hm-mark-{}", std::process::id()));
        let cmd = format!("/no/such$(touch {0}); 'x;touch {0}'", mark.display());
        missing_in(&cmd, Route::default());
        assert!(!mark.exists());
    }

    #[test]
    fn the_warning_says_what_and_where() {
        let p: Proposal = serde_json::from_str(r#"{"command":"a | b","explanation":""}"#).unwrap();
        let names = |n: &[&str]| n.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(list(&names(&["a", "b", "c"])), "`a`, `b` and `c`");
        let one = warning(&names(&["a"]), &p, Route::default());
        assert_eq!(one, "`a` was not found here, so this is likely to fail");
        let to_prompt = true;
        let two = warning(
            &names(&["a", "b"]),
            &p,
            Route {
                zsh: true,
                to_prompt,
                names: None,
            },
        );
        assert!(two.contains("only if they are aliases"), "{two}");
    }
}
