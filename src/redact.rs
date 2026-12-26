//! Takes what looks like a secret out of text before it leaves the machine or
//! is written to a file. It goes by shape and by name, so it can miss one; it
//! is a net under the user and not a promise. See docs/design.md, Knowledge
//! store.

use std::ops::Range;
use std::sync::OnceLock;

/// What stands where a secret was.
pub const MARK: &str = "[redacted]";

/// Starts of the keys that services hand out, with the least that follows,
/// and whether that has to look random too: `sk-` starts file names as well.
#[rustfmt::skip]
const PREFIXES: &[(&str, usize, bool)] = &[
    ("sk-", 16, true), ("sk_live_", 16, false), ("sk_test_", 16, false),
    ("rk_live_", 16, false), ("rk_test_", 16, false), ("whsec_", 16, false),
    ("ghp_", 20, false), ("gho_", 20, false), ("ghu_", 20, false), ("ghs_", 20, false),
    ("ghr_", 20, false), ("github_pat_", 20, false), ("glpat-", 16, false),
    ("xoxb-", 12, false), ("xoxp-", 12, false), ("xoxa-", 12, false), ("xoxr-", 12, false),
    ("xoxs-", 12, false), ("xapp-", 12, false),
    ("AKIA", 16, false), ("ASIA", 16, false), ("AIza", 30, false), ("ya29.", 20, false),
    ("npm_", 20, true), ("hf_", 20, true), ("pypi-", 20, true), ("dop_v1_", 20, false),
    ("tskey-", 12, true), ("AGE-SECRET-KEY-", 20, false), ("SG.", 20, true),
];

/// A name that ends like this holds a secret, whatever the value looks like.
#[rustfmt::skip]
const SECRET: &[&str] = &[
    "password", "passwd", "passphrase", "_pwd", "-pwd", "secret", "token", "credential",
    "credentials", "apikey", "api_key", "api-key", "accesskey", "access_key", "access-key",
    "secretkey", "secret_key", "secret-key", "privatekey", "private_key", "private-key",
];

/// These may, so the value has to look like one: `sort --key=2`.
const PERHAPS: &[&str] = &["key", "auth", "pass"];

/// Values that are no secret, and words that follow an option in a sentence.
#[rustfmt::skip]
const PLAIN: &[&str] = &[
    "true", "false", "yes", "no", "null", "none", "flag", "option", "argument", "mean", "means",
    "do", "does", "is", "in", "and", "or", "for", "to", "with", "on", "off",
];

/// The API key that hm is set up to use.
static OWN: OnceLock<String> = OnceLock::new();

/// `text` with [`MARK`] in place of each secret.
pub fn redact(text: &str) -> String {
    static KNOWN: OnceLock<Vec<String>> = OnceLock::new();
    let known = KNOWN.get_or_init(from_env);
    match OWN.get() {
        Some(own) => without(&text.replace(own, MARK), known),
        None => without(text, known),
    }
}

/// From here on, the value of this variable is secret whatever it is called
/// and looks like. But for a short one: those are the made-up words that local
/// servers are given, and may be in a command as well.
pub fn keep_secret(var: &str) {
    if let Ok(key) = std::env::var(var)
        && key.len() >= LEAST_KEY
    {
        let _ = OWN.set(key);
    }
}

/// The least length of a key that is told by its value alone.
pub const LEAST_KEY: usize = 12;

/// The keys in the environment, hm's own among them: known to be secret even
/// where nothing about their shape says so.
fn from_env() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, value)| {
            (ends(name, SECRET) || ends(name, PERHAPS)) && !value.starts_with('/') && random(value)
        })
        .map(|(_, value)| value)
        .collect()
}

fn without(text: &str, known: &[String]) -> String {
    let mut found: Vec<Range<usize>> = vec![];
    for value in known {
        found.extend(text.match_indices(value).map(|(i, v)| i..i + v.len()));
    }
    private_keys(text, &mut found);
    prefixed(text, &mut found);
    named(text, &mut found);
    options(text, &mut found);
    authorization(text, &mut found);
    in_urls(text, &mut found);

    found.sort_by_key(|r| r.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for r in found {
        if r.start >= at {
            out.push_str(&text[at..r.start]);
            out.push_str(MARK);
        }
        at = at.max(r.end);
    }
    out.push_str(&text[at..]);
    out
}

fn ends(name: &str, list: &[&str]) -> bool {
    let name = name.to_ascii_lowercase();
    list.iter().any(|s| name.ends_with(s))
}

/// Long, and letters and digits run together, as in no name or word.
fn random(s: &str) -> bool {
    s.len() >= 16
        && s.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| {
            run.len() >= 10
                && run.contains(|c: char| c.is_ascii_digit())
                && run.contains(|c: char| c.is_ascii_alphabetic())
        })
}

fn in_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}

fn private_keys(text: &str, found: &mut Vec<Range<usize>>) {
    for (start, _) in text.match_indices("-----BEGIN ") {
        let rest = &text[start..];
        let title = rest["-----BEGIN ".len()..].split("-----").next();
        if !title.is_some_and(|t| t.contains("PRIVATE KEY")) {
            continue;
        }
        let end = rest.find("-----END ").map_or(rest.len(), |i| {
            let tail = &rest[i + "-----END ".len()..];
            tail.find("-----")
                .map_or(rest.len(), |j| i + "-----END ".len() + j + "-----".len())
        });
        found.push(start..start + end);
    }
}

fn prefixed(text: &str, found: &mut Vec<Range<usize>>) {
    let starts = |i: usize| !text[..i].ends_with(|c: char| c.is_ascii_alphanumeric());
    let token = |from: usize, more: &str| {
        text[from..]
            .find(|c: char| !(in_name(c) || more.contains(c)))
            .map_or(text.len(), |n| from + n)
    };
    for (prefix, least, must_look_random) in PREFIXES {
        for (i, _) in text.match_indices(prefix).filter(|(i, _)| starts(*i)) {
            let from = i + prefix.len();
            let end = token(from, if prefix.ends_with('.') { "." } else { "" });
            let rest = &text[from..end];
            if rest.len() >= *least && (!must_look_random || random(rest)) {
                found.push(i..end);
            }
        }
    }
    // A JSON web token: three parts, the first of which is `{"` in base64.
    for (i, _) in text.match_indices("eyJ").filter(|(i, _)| starts(*i)) {
        let end = token(i, ".");
        if end - i >= 30 && text[i..end].contains('.') {
            found.push(i..end);
        }
    }
}

/// The value that starts at `at`, without its quotes, and whether it had any.
/// `None` if there is nothing to hide: a variable, a gap, a pattern.
fn value(text: &str, at: usize) -> Option<(Range<usize>, bool)> {
    let rest = &text[at..];
    // JSON may itself be inside a quoted shell argument. Its delimiters
    // are then \" and a quote inside the value is written \\\".
    let open = rest.trim_start_matches('\\');
    let prefix = rest.len() - open.len();
    let (start, quote) = match open.chars().next()? {
        q @ ('"' | '\'') => (text.len() - open.len() + 1, Some(q)),
        _ => (at, None),
    };
    let mut end = text.len();
    let mut slashes = 0;
    for (i, c) in text[start..].char_indices() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        let over = match quote {
            // A literal backslash takes two backslashes at each level.
            Some(q) => c == '\n' || (c == q && slashes % (2 * (prefix + 1)) == prefix),
            None => slashes % 2 == 0 && (c.is_whitespace() || ";&|()<>\"'`}".contains(c)),
        };
        if over {
            end = start + i - if quote == Some(c) { prefix } else { 0 };
            break;
        }
        slashes = 0;
    }
    let v = &text[start..end];
    // Older session files can have a mark followed by a secret's suffix.
    let shown = v.starts_with(['$', '`', '<'])
        || v == MARK
        || !v.contains(char::is_alphanumeric)
        || PLAIN.contains(&v.to_ascii_lowercase().as_str());
    (!shown).then(|| (start..start + v.len(), quote.is_some()))
}

/// `NAME=value`, `name: value`, `"name": "value"`, `--name=value`,
/// `?name=value`.
fn named(text: &str, found: &mut Vec<Range<usize>>) {
    for (i, sep) in text.match_indices(['=', ':']) {
        let before = text[..i].trim_end_matches(' ');
        let name_end = before.trim_end_matches(['"', '\'', '\\']);
        let name = &name_end[name_end.trim_end_matches(in_name).len()..];
        // `[ "$token" = x ]` is a comparison, and `${token:=x}` has its own.
        let var = name_end[..name_end.len() - name.len()].ends_with(['$', '{']);
        if name.is_empty() || var {
            continue;
        }
        let after = text[i + 1..].trim_start_matches('=');
        let gap = after.len() - after.trim_start_matches(' ').len();
        let from = text.len() - after.len() + gap;
        let Some((range, quoted)) = value(text, from) else {
            continue;
        };
        let v = &text[range.clone()];
        // Written close, it is an assignment. With a space it may be a
        // sentence, so the value has to be more than a word.
        let ahead = &name_end[..name_end.len() - name.len()];
        let header = in_header(ahead) || (name.starts_with("-H") && ahead.ends_with(' '));
        let close = (sep == "=" && gap == 0 && before.len() == i) || header;
        let says_so = close || quoted || v.contains(|c: char| !c.is_alphabetic());
        // A colon without a space is part of an address or a time.
        let apart = sep == "=" || gap > 0 || quoted || header;
        if apart && ((ends(name, SECRET) && says_so) || (ends(name, PERHAPS) && random(v))) {
            found.push(range);
        }
    }
}

/// Whether what follows this is the name of a header: `curl -H 'Name:value'`.
fn in_header(before: &str) -> bool {
    let before = before.trim_end_matches(['"', '\'', '\\']);
    let flag = before.trim_end_matches([' ', '=']);
    flag.ends_with(" -H") || flag.ends_with(" --header")
}

/// `--password value`, and the password in `curl -u user:password`.
fn options(text: &str, found: &mut Vec<Range<usize>>) {
    for (i, _) in text.match_indices("--") {
        let name = &text[i + 2..];
        let name = &name[..name.find(|c| !in_name(c)).unwrap_or(name.len())];
        let from = i + 2 + name.len();
        let gap = text[from..].len() - text[from..].trim_start_matches(' ').len();
        if gap > 0
            && ends(name, SECRET)
            && !text[from + gap..].starts_with('-')
            && let Some((range, _)) = value(text, from + gap)
        {
            found.push(range);
        }
    }
    if !text.contains("curl") {
        return;
    }
    for flag in [" -u", " --user"] {
        for (i, _) in text.match_indices(flag) {
            let from = i + flag.len();
            let gap = text[from..].len() - text[from..].trim_start_matches([' ', '=']).len();
            if let Some((range, _)) = value(text, from + gap)
                && let Some((_, password)) = text[range.clone()].split_once(':')
                && !password.is_empty()
                && !password.starts_with('$')
            {
                found.push(range.end - password.len()..range.end);
            }
        }
    }
}

/// `Authorization: Bearer …`, keeping the scheme, and `Bearer …` elsewhere.
fn authorization(text: &str, found: &mut Vec<Range<usize>>) {
    let lower = text.to_ascii_lowercase();
    for (i, word) in lower.match_indices("authorization") {
        let rest = &text[i + word.len()..];
        let after = rest.trim_start_matches(['"', '\'', '\\', ' ']);
        let Some(after) = after.strip_prefix([':', '=']) else {
            continue;
        };
        let after = after.trim_start_matches([' ', '"', '\'', '\\']);
        let v = &after[..after.find(['"', '\'', '\\', '\n']).unwrap_or(after.len())];
        let v = match v.split_once(' ') {
            Some((_, credential)) => credential.trim_start(),
            None => v,
        };
        let v = v.split([' ', '$', '<']).next().unwrap_or_default();
        let start = text.len() - after.len() + (after.find(v).unwrap_or(0));
        if v.len() >= 6 {
            found.push(start..start + v.len());
        }
    }
    for (i, word) in lower.match_indices("bearer ") {
        let from = i + word.len();
        let end = text[from..]
            .find(|c: char| !(in_name(c) || ".~+/=".contains(c)))
            .map_or(text.len(), |n| from + n);
        let v = &text[from..end];
        if v.len() >= 12 && v.contains(|c: char| c.is_ascii_digit()) {
            found.push(from..end);
        }
    }
}

/// `https://user:password@host`, and a token alone before the `@`.
fn in_urls(text: &str, found: &mut Vec<Range<usize>>) {
    for (i, sep) in text.match_indices("://") {
        let from = i + sep.len();
        let host = &text[from..];
        let host = &host[..host
            .find(|c: char| c.is_whitespace() || "/?#\"'`<>".contains(c))
            .unwrap_or(host.len())];
        let Some((user, _)) = host.rsplit_once('@') else {
            continue;
        };
        match user.split_once(':') {
            Some((name, password)) if !password.is_empty() && !password.starts_with('$') => {
                let start = from + name.len() + 1;
                if password != MARK {
                    found.push(start..start + password.len());
                }
            }
            None if random(user) => found.push(from..from + user.len()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(text: &str) -> String {
        without(text, &[])
    }

    /// Put together here, so that no scanner takes this file for a leak.
    fn key(prefix: &str) -> String {
        format!("{prefix}{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8")
    }

    #[test]
    fn keys_go_by_their_shape() {
        for prefix in [
            "sk-ant-api03-",
            "sk-proj-",
            "ghp_",
            "github_pat_",
            "xoxb-",
            "AKIA",
            "AIza",
            "npm_",
            "hf_",
        ] {
            let k = key(prefix);
            assert_eq!(clean(&format!("use {k} now")), "use [redacted] now");
            assert_eq!(clean(&format!("'{k}'")), "'[redacted]'");
        }
        let jwt = format!("{}.{}.{}", key("eyJ"), key("eyJ"), key(""));
        assert_eq!(clean(&format!("t={jwt};")), "t=[redacted];");
        let pem = "a\n-----BEGIN RSA PRIVATE KEY-----\nMII\nx\n-----END RSA PRIVATE KEY-----\nb";
        assert_eq!(clean(pem), "a\n[redacted]\nb");
        // Cut short, as in a listing: all that is there goes.
        assert_eq!(clean("-----BEGIN PRIVATE KEY-----\nMII"), MARK);
    }

    #[test]
    fn values_go_by_their_name() {
        for (text, want) in [
            ("DB_PASSWORD=hunter2 make", "DB_PASSWORD=[redacted] make"),
            (
                "export API_TOKEN='a b c'; x",
                "export API_TOKEN='[redacted]'; x",
            ),
            ("password=a\\ b c", "password=[redacted] c"),
            ("my password: hunter2", "my password: [redacted]"),
            ("password = \"letmein\"", "password = \"[redacted]\""),
            (
                r#"{"clientSecret": "letmein"}"#,
                r#"{"clientSecret": "[redacted]"}"#,
            ),
            (
                r#"-d "{\"password\":\"letmein\",\"a\":1}""#,
                r#"-d "{\"password\":\"[redacted]\",\"a\":1}""#,
            ),
            ("x --password letmein -v", "x --password [redacted] -v"),
            ("x --api-key=abc -v", "x --api-key=[redacted] -v"),
            ("http://h/?token=abc&n=1", "http://h/?token=[redacted]&n=1"),
            ("X-Api-Key: abc123", "X-Api-Key: [redacted]"),
            (
                "curl -H 'X-Api-Key:abc123def' h",
                "curl -H 'X-Api-Key:[redacted]' h",
            ),
            (
                "curl -HX-Auth-Token:abcdef h",
                "curl -HX-Auth-Token:[redacted] h",
            ),
            (
                "curl --header=\"X-Secret:abcdef\" h",
                "curl --header=\"X-Secret:[redacted]\" h",
            ),
            ("DB_PWD=x9", "DB_PWD=[redacted]"),
            ("MY_KEY=a1b2c3d4e5f6g7h8", "MY_KEY=[redacted]"),
        ] {
            assert_eq!(clean(text), want);
        }
    }

    #[test]
    fn escaped_quotes_do_not_end_a_secret() {
        for (text, want) in [
            (
                r#"{"password":"abc\"def12345678","ok":1}"#,
                r#"{"password":"[redacted]","ok":1}"#,
            ),
            (
                r#"DB_PASSWORD="foo\"bar12345678" make"#,
                r#"DB_PASSWORD="[redacted]" make"#,
            ),
            (
                r#"--token "abc\\\"déf" here"#,
                r#"--token "[redacted]" here"#,
            ),
            (r#"--token "abc\\" here"#, r#"--token "[redacted]" here"#),
            (
                r#"-d "{\"password\":\"abc\\\"def\",\"ok\":1}""#,
                r#"-d "{\"password\":\"[redacted]\",\"ok\":1}""#,
            ),
            (r#"password="abc\"def"#, r#"password="[redacted]"#),
            (r#"password="[redacted]\"def""#, r#"password="[redacted]""#),
        ] {
            assert_eq!(clean(text), want);
            assert_eq!(clean(want), want);
        }
    }

    #[test]
    fn logins_go() {
        for (text, want) in [
            (
                "curl -H 'Authorization: Bearer abcdef' h",
                "curl -H 'Authorization: Bearer [redacted]' h",
            ),
            (
                "curl -H \"Authorization: Basic dXNlcjpwYXNz\" h",
                "curl -H \"Authorization: Basic [redacted]\" h",
            ),
            ("a bearer abcdef123456 x", "a bearer [redacted] x"),
            ("curl -u me:letmein h", "curl -u me:[redacted] h"),
            (
                "curl --user 'me:letmein' h",
                "curl --user 'me:[redacted]' h",
            ),
            (
                "git clone https://me:letmein@example.com/x",
                "git clone https://me:[redacted]@example.com/x",
            ),
            (
                "psql postgres://me:p@ss@db/x",
                "psql postgres://me:[redacted]@db/x",
            ),
        ] {
            assert_eq!(clean(text), want);
        }
    }

    #[test]
    fn what_only_looks_like_one_stays() {
        for text in [
            "find . -type f \\( -iname '*.mkv' -o -iname '*.avi' \\) -print0",
            "sort -t: -k2 --key=2,2 --key=3n",
            "PWD=/tmp OLDPWD=/x",
            "curl -H \"Authorization: Bearer $TOKEN\" https://example.com:8080/a@b",
            "curl -u \"me:$PASS\" h",
            "TOKEN=$(op read op://x/y) make",
            "PASSWORD=\"$PASSWORD\" make",
            "[ \"$password\" = secretly ]",
            "echo ${TOKEN:-none}",
            "grep -r 'password=' .",
            "grep -rE 'password=.*' .",
            "max_tokens=500 tokens=12",
            "docker run -u root:root x",
            "curl https://example.com -o sk-learn-tutorial-2024-notes.html",
            "how do I reset my password: use passwd",
            "what does --token do",
            "ssh <user>@<host>",
            "git@github.com:me/token.git",
            "curl -H 'Accept:text/html' -H 'X-Token:$TOKEN' http://h:80",
            "ssh -L token:80:h x",
            "secret_santa.txt\nkeynote.key\npasswords.kdbx",
            "-----BEGIN CERTIFICATE-----\nMII",
            "é=ü: ñ://ö@",
        ] {
            assert_eq!(clean(text), text);
        }
    }

    #[test]
    fn a_known_secret_goes_wherever_it_is() {
        let known = ["0123abcd.xyz".to_owned()];
        assert_eq!(without("a0123abcd.xyzb", &known), "a[redacted]b");
        assert!(random(&key("")) && !random("postgres") && !random("a-long-name-of-2024"));
    }

    #[test]
    fn twice_is_the_same_as_once() {
        let k = key("sk-");
        let text = format!(
            "TOKEN={k} curl -u a:b -H 'Authorization: Bearer {k}' --password x https://a:b@c"
        );
        let once = clean(&text);
        assert_eq!(once.matches(MARK).count(), 5, "{once}");
        assert_eq!(clean(&once), once);
    }

    #[test]
    fn odd_text_does_not_crash() {
        let parts = [
            "password",
            "=",
            ":",
            " ",
            "\"",
            "\\",
            "'",
            "é",
            "--token",
            "://",
            "@",
            "$",
            "-u",
            "curl ",
            "Authorization",
            "-----BEGIN ",
            "PRIVATE KEY-----",
            "-----END ",
            "eyJ",
            "sk-",
        ];
        let mut n: usize = 7;
        for _ in 0..20_000 {
            let mut s = String::new();
            for _ in 0..8 {
                n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                s.push_str(parts[(n >> 33) % parts.len()]);
            }
            let once = clean(&s);
            assert!(clean(&once).len() <= once.len() + MARK.len() * 4, "{s}");
        }
    }
}
