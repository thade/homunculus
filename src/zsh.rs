//! Whether zsh makes of a line what bash does. Lines are rated as bash reads
//! them, and those at a zsh prompt are not run by bash.

/// Whether a line that only reads in bash may do more in zsh. That calculates
/// in some places where bash does not, and a value such as `a[$(cmd)]` runs
/// `cmd` when it is calculated with. Found by trying them:
///
/// - a subscript without braces, `$a[$i]`, in double quotes as well;
/// - numbers for `printf`, `read -t` and `test -t`;
/// - `*(e:cmd:)`, and what makes one of a value: `${(e)x}`, `$~x`.
///
/// Anything here that is hard to follow counts as such a place.
pub fn may_do_more(line: &str) -> bool {
    commands(line).is_none_or(|all| all.iter().any(|words| calculates(words)))
}

/// Whether a command has an argument that zsh calculates with, and that is
/// not a plain number or word.
fn calculates(words: &[String]) -> bool {
    let plain = |w: &String| {
        w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-+./:,%".contains(c))
    };
    let is = |w: &String, names: &[&str]| names.contains(&w.rsplit('/').next().unwrap_or_default());
    words.iter().enumerate().any(|(i, name)| {
        let args = &words[i + 1..];
        if is(name, &["read"]) {
            !args.iter().all(plain)
        } else if is(name, &["test", "["]) {
            args.windows(2)
                .any(|w| matches!(w[0].as_str(), "-t" | "-v") && !plain(&w[1]))
        } else if is(name, &["printf"]) {
            let format = args.iter().find(|w| w.as_str() != "--");
            !args.iter().all(plain) && !format.is_some_and(|f| only_text(f))
        } else {
            false
        }
    })
}

/// Whether a format for `printf` has no numbers in it: `%s`, `%-10s`, `%%`.
fn only_text(format: &str) -> bool {
    !format.contains('$')
        && format.replace("%%", "").split('%').skip(1).all(|rest| {
            rest.trim_start_matches(|c: char| c == '-' || c == '.' || c.is_ascii_digit())
                .starts_with(['s', 'b', 'q'])
        })
}

/// What is being read: the line, or what is in a bracket in it.
#[derive(Default)]
struct Reading {
    words: Vec<String>,
    word: Option<String>,
    /// In double quotes.
    quoted: bool,
}

/// The words of every command in the line, without their quotes. `None` if
/// it has something that zsh has a reading of its own for.
fn commands(line: &str) -> Option<Vec<Vec<String>>> {
    let mut all: Vec<Vec<String>> = vec![];
    let mut outside: Vec<Reading> = vec![];
    let mut now = Reading::default();
    let mut before = '\n';
    let mut at = 0;
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at + c.len_utf8()..];
        let mut used = c.len_utf8();
        match c {
            '`' => return None,
            '\\' => {
                let next = rest.chars().next()?;
                used += next.len_utf8();
                now.word.get_or_insert_default().push(next);
            }
            '"' => {
                now.quoted = !now.quoted;
                now.word.get_or_insert_default();
            }
            '$' => {
                let n = expansion(rest, now.quoted)?;
                used += n;
                now.word
                    .get_or_insert_default()
                    .push_str(&line[at..at + used]);
                if rest[..n].ends_with('(') {
                    outside.push(std::mem::take(&mut now));
                }
            }
            _ if now.quoted => now.word.get_or_insert_default().push(c),
            '\'' => {
                let end = rest.find('\'')?;
                now.word.get_or_insert_default().push_str(&rest[..end]);
                used += end + 1;
            }
            // In a sum, or after a bracket, the two may not agree on it.
            '#' if now.word.is_none() && (!outside.is_empty() || before == ')') => return None,
            '#' if now.word.is_none() => used += rest.find('\n').unwrap_or(rest.len()),
            '(' => {
                // `x=(1 2)`; any other word before it makes it a pattern.
                let list = |w: &String| {
                    let name = w.trim_end_matches('=').trim_end_matches('+');
                    w.ends_with('=') && !name.is_empty() && name.chars().all(in_name)
                };
                if now.word.as_ref().is_some_and(|w| !list(w)) || before == ')' {
                    return None;
                }
                outside.push(std::mem::take(&mut now));
            }
            ')' => {
                let inside = std::mem::replace(&mut now, outside.pop()?);
                all.push(inside.words.into_iter().chain(inside.word).collect());
            }
            ' ' | '\t' => now.words.extend(now.word.take()),
            ';' | '&' | '|' | '\n' => {
                now.words.extend(now.word.take());
                all.push(std::mem::take(&mut now.words));
            }
            '<' if rest.starts_with("<<") => {
                used += 2;
                now.words.extend(now.word.take());
            }
            // The text below it has rules of its own.
            '<' if rest.starts_with('<') => return None,
            '<' | '>' => now.words.extend(now.word.take()),
            // `~[x]` runs a function of the user's.
            '[' if before == '~' => return None,
            _ => now.word.get_or_insert_default().push(c),
        }
        before = c;
        at += used;
    }
    if now.quoted || !outside.is_empty() {
        return None;
    }
    all.push(now.words.into_iter().chain(now.word).collect());
    Some(all)
}

fn in_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// How much of `rest`, what follows a `$`, belongs to it. Up to the bracket
/// for `$(`. `None` if zsh may do more with it.
fn expansion(rest: &str, quoted: bool) -> Option<usize> {
    let next = rest.chars().next().unwrap_or(' ');
    let len = match next {
        '(' => return Some(1),
        '{' => {
            let inside = &rest[1..rest.find('}')?];
            let name = inside.strip_prefix('#').unwrap_or(inside);
            // Nothing in it that could end it elsewhere.
            if !name.starts_with(|c| in_name(c) || "?@*".contains(c))
                || inside.contains(['"', '\'', '`', '\\', '$', '(', '[', '{'])
            {
                return None;
            }
            return Some(inside.len() + 2);
        }
        '\'' if !quoted => {
            let mut escaped = false;
            let end = rest[1..].find(|c| {
                let ends = c == '\'' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            })?;
            return Some(end + 2);
        }
        '[' | '~' | '=' | '^' | '+' => return None,
        '#' | '?' | '!' | '$' | '@' | '*' | '-' => 1,
        c if in_name(c) => 0,
        _ => return Some(0),
    };
    let after = rest[len..].trim_start_matches(in_name);
    (!after.starts_with('[')).then(|| rest.len() - after.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyday_lines_are_the_same_in_zsh() {
        for line in [
            "ls *.txt",
            "ls -la **/*.[ch] file[0-9].txt",
            "grep -c foo \"$HOME/x\"",
            "find . \\( -name '*.a' -o -name \"*.b\" \\) 2>/dev/null | wc -l",
            "for f in *.txt; do echo \"${f%.txt}: $(wc -l < \"$f\")\"; done",
            "awk '{ printf \"%d\\n\", $1 }' f | sort -n",
            "cd \"$(git rev-parse --show-toplevel)\" && ls",
            "[ \"$n\" -gt 5 ] && echo big",
            "[ -f \"$x\" ] || [ -t 1 ]",
            "(ls; pwd) | cat # don't count (these)",
            "arr=(1 2 3); echo \"${#arr}\" $# $?",
            "printf '%-10s %s\\n' \"$a\" \"$b\"",
            "printf '%d' 5",
            "read -r -t 5 line",
            "wc -c <<< \"$x\"",
            "echo $'it\\'s $a[1]' '$a[$i]' \"\\$a[$i]\"",
            "echo \"wow!tab\"=$((50+5))1",
            "grep 'x$' f; echo \"cost: 5$\"",
        ] {
            assert!(!may_do_more(line), "{line}");
        }
    }

    #[test]
    fn what_zsh_calculates_with_is_not() {
        for line in [
            "i='arr[$(touch x)]'; echo \"$arr[$i]\"",
            "echo $arr[$i]",
            "echo $#arr[$i]",
            "echo \"$@[$i]\"",
            "echo $?[$i]",
            "echo $+arr[$i]",
            "echo $[i]",
            "echo $~i",
            "echo \"${(e)i}\"",
            "echo \"${a[$i]}\"",
            "echo *(e:'touch x':)",
            "echo x(#qe:'touch x':)",
            "cat =(touch x)",
            "echo \"$(ls *(e:'touch x':))\"",
            "echo \"$(echo $a[$i])\"",
            "printf %d 'a[$(touch x)]'",
            "'printf' -- \"%x\" $i",
            "printf \"$f\" $i",
            "echo $(printf %d \"$i\")",
            "printf %d $(echo 1) $i",
            "printf %d \"$(echo \"1\")\" \"$i\"",
            "read -t $i x",
            "[ -t \"$i\" ]",
            "test -v $i",
            // What the reading here could lose its way in.
            "echo `echo $a[$i]`",
            "echo \"${x:-\"'\"}$a[$i]'\"",
            "(ls)#'\n$a[$i]'",
            "echo x # don't\necho $a[$i] '",
            "cat <<E\n'\nE\necho $a[$i] '",
            "echo \"unclosed",
            "f() { ls; }",
        ] {
            assert!(may_do_more(line), "{line}");
        }
    }
}
