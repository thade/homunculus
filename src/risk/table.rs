//! What hm knows about programs: which are read-only and with which flags,
//! which are dangerous, and which run another program.
//!
//! To add a program to the read tier, list the flags known to be safe in
//! every version of it (GNU, BSD, busybox) and nothing else. `Any` is for a
//! program that cannot write a file or run a program whatever it is given.

use super::word::Word;

/// `Err` holds the reason, when there is a better one than "not in the table".
type Check = Result<(), Option<String>>;

enum Rule {
    /// Read-only with any arguments.
    Any,
    /// Only with these flags: letters that stand alone, letters whose value
    /// may be attached, long flags; and at most this many operands.
    Flags(&'static str, &'static str, &'static [&'static str], usize),
    /// As `Flags`, for programs whose long flags have one dash.
    Words(&'static [&'static str]),
    /// By the first argument.
    Sub(&'static [(&'static str, Rule)]),
    Check(fn(&[Word]) -> Check),
}

use Rule::{Any, Check as Custom, Flags, Sub, Words};

const MANY: usize = usize::MAX;
/// No flags and no operands.
const BARE: Rule = Flags("", "", &[], 0);

/// Where the system's own programs are; `./ls` could be anything.
pub const STANDARD_DIRS: &[&str] = &[
    "/bin",
    "/usr/bin",
    "/sbin",
    "/usr/sbin",
    "/usr/local/bin",
    "/opt/homebrew/bin",
];

#[rustfmt::skip]
const READ: &[(&str, Rule)] = &[
    // The shell's own.
    ("cd", Any), ("pushd", Any), ("popd", Any), ("dirs", Flags("lpv", "", &[], 0)),
    ("pwd", Any), ("echo", Any), ("true", Any), ("false", Any), (":", Any), ("type", Any),
    ("exit", Any), ("return", Any), ("break", Any), ("continue", Any), ("wait", Flags("nf", "", &[], MANY)),
    ("printf", Custom(printf)), ("read", Custom(read)), ("history", Flags("0123456789", "", &[], 1)),
    ("jobs", Flags("lprs", "", &[], MANY)),
    // Files.
    ("ls", Any), ("cat", Any), ("tac", Any), ("head", Any), ("tail", Any), ("wc", Any),
    ("stat", Any), ("du", Any), ("df", Any), ("basename", Any), ("dirname", Any),
    ("realpath", Any), ("readlink", Any), ("find", Custom(find)),
    ("file", Flags("bhiIkLNprsz0", "F", &["--brief", "--mime", "--mime-type", "--mime-encoding", "--dereference"], MANY)),
    ("fd", FD), ("fdfind", FD), ("eza", Any), ("exa", Any),
    ("tree", Custom(tree)), ("mdls", Words(&["-name", "-raw", "-nullMarker"])), ("mdfind", Any), ("tar", Custom(tar)), ("unzip", Custom(unzip)), ("zipinfo", Any),
    // Text.
    ("grep", Any), ("egrep", Any), ("fgrep", Any), ("cut", Any), ("tr", Any), ("nl", Any),
    ("paste", Any), ("comm", Any), ("join", Any), ("rev", Any), ("fold", Any), ("fmt", Any),
    ("column", Any), ("od", Any), ("hexdump", Any), ("strings", Any), ("diff", Any), ("cmp", Any),
    ("jq", Any), ("bc", Any), ("seq", Any), ("expr", Any), ("zcat", Flags("f", "", &[], MANY)),
    ("md5", Any), ("md5sum", Any), ("shasum", Any), ("sha1sum", Any), ("sha256sum", Any),
    ("sha512sum", Any), ("cksum", Any), ("b2sum", Any),
    ("sort", Flags("bdfghiMnrRVcCmsuz", "kt", &["--numeric-sort", "--reverse", "--unique",
        "--human-numeric-sort", "--version-sort", "--key", "--field-separator", "--ignore-case",
        "--zero-terminated", "--stable", "--general-numeric-sort", "--month-sort"], MANY)),
    ("uniq", Flags("cdDiuz", "fsw", &["--count", "--repeated", "--unique", "--ignore-case"], 1)),
    ("xxd", Flags("bEiprup", "cglos", &[], 1)),
    ("sed", Custom(sed)), ("awk", Custom(awk)), ("gawk", Custom(awk)), ("mawk", Custom(awk)),
    ("rg", Flags("acFiHIlLnNopPqsSUuvVwx0.", "ABCdeEfgjmMrtT", &["--files", "--hidden", "--no-ignore",
        "--type", "--type-not", "--glob", "--iglob", "--count", "--count-matches", "--files-with-matches",
        "--files-without-match", "--line-number", "--no-line-number", "--ignore-case", "--smart-case",
        "--fixed-strings", "--word-regexp", "--context", "--after-context", "--before-context",
        "--max-count", "--max-depth", "--multiline", "--only-matching", "--no-heading", "--heading",
        "--color", "--sort", "--sortr", "--stats", "--json", "--no-filename", "--with-filename",
        "--invert-match", "--pcre2", "--null", "--no-messages", "--follow", "--regexp", "--column",
        "--vimgrep", "--trim", "--text", "--replace", "--type-list"], MANY)),
    ("bat", Flags("Apnl", "Hr", &["--plain", "--number", "--language", "--style", "--color", "--line-range"], MANY)),
    ("less", Custom(less)), ("more", Custom(less)),
    // The system.
    ("date", Custom(date)), ("cal", Any), ("uname", Any), ("sw_vers", Any), ("arch", BARE),
    ("whoami", Any), ("id", Any), ("groups", Any), ("who", Any), ("w", Any), ("last", Any),
    ("uptime", Any), ("hostname", Flags("sfIAid", "", &[], 0)), ("which", Any), ("whereis", Any),
    ("locale", Any), ("printenv", Any), ("env", BARE), ("sleep", Any), ("clear", Any),
    ("man", Custom(man)), ("mount", Flags("lv", "", &[], 0)), ("pbpaste", Any),
    ("ps", Any), ("pgrep", Any), ("free", Any), ("vmstat", Any), ("nproc", Any), ("lscpu", Any),
    ("lsblk", Any), ("lsusb", Any), ("lspci", Flags("vnktmbDPx", "sd", &[], MANY)), ("vm_stat", Any), ("system_profiler", Any),
    ("top", Flags("0123456789", "bdlnosUu", &[], MANY)), ("netstat", Any),
    ("lsof", Flags("abCFlnNPRtUVw", "FcdgipsTu", &[], MANY)),
    ("ss", Flags("0467aelmnoprstuwxH", "f", &["--listening", "--tcp", "--udp", "--numeric", "--processes", "--all", "--summary"], MANY)),
    ("ifconfig", Flags("alL", "", &[], 1)), ("sysctl", Custom(sysctl)),
    ("dmesg", Flags("HkLtTxw", "l", &["--human", "--ctime", "--follow", "--level"], 0)),
    ("journalctl", Flags("abefklqrx", "nopStuU", &["--since", "--until", "--unit", "--no-pager",
        "--follow", "--lines", "--output", "--priority", "--boot", "--user", "--disk-usage", "--list-boots"], MANY)),
    ("crontab", Custom(crontab)),
    ("nvidia-smi", Flags("L", "", &["--query-gpu", "--query-compute-apps", "--format", "--list-gpus"], 0)),
    ("ffprobe", Custom(ffprobe)),
    // By subcommand.
    ("command", Custom(command)),
    ("git", Custom(git)),
    ("docker", Sub(&[("ps", Any), ("images", Any), ("logs", Any), ("inspect", Any), ("version", Any),
        ("info", Any), ("stats", Any), ("top", Any), ("port", Any), ("diff", Any), ("history", Any),
        ("container", Sub(&[("ls", Any), ("list", Any), ("inspect", Any), ("logs", Any)])),
        ("image", Sub(&[("ls", Any), ("list", Any), ("inspect", Any), ("history", Any)])),
        ("volume", Sub(&[("ls", Any), ("list", Any), ("inspect", Any)])),
        ("network", Sub(&[("ls", Any), ("list", Any), ("inspect", Any)])),
        ("system", Sub(&[("df", Any), ("info", Any)])),
        ("compose", Sub(&[("ps", Any), ("logs", Any), ("ls", Any), ("images", Any), ("top", Any)]))])),
    ("systemctl", Sub(&[("status", SYSTEMCTL), ("is-active", SYSTEMCTL), ("is-enabled", SYSTEMCTL),
        ("is-failed", SYSTEMCTL), ("show", SYSTEMCTL), ("cat", SYSTEMCTL), ("list-units", SYSTEMCTL),
        ("list-unit-files", SYSTEMCTL), ("list-timers", SYSTEMCTL), ("--failed", BARE)])),
    ("launchctl", Sub(&[("list", Any), ("print", Any)])),
    ("brew", Sub(&[("list", Any), ("ls", Any), ("leaves", Any),
        ("deps", Flags("n", "", &["--tree", "--installed", "--direct", "--union", "--full-name", "--annotate",
            "--include-build", "--include-optional", "--include-test", "--formula", "--cask", "--topological"], MANY)), ("uses", Any),
        ("--prefix", Any), ("--version", Any), ("--cellar", Any)])),
    ("kubectl", Sub(&[("get", KUBECTL), ("describe", KUBECTL), ("top", KUBECTL),
        ("logs", Flags("fp", "nlc", &["--follow", "--previous", "--namespace", "--selector", "--container",
            "--all-containers", "--tail", "--since", "--since-time", "--timestamps", "--prefix"], MANY))])),
    ("gh", Sub(&[
        ("pr", Sub(&[("list", GH), ("view", GH), ("status", GH), ("checks", GH), ("diff", GH)])),
        ("issue", Sub(&[("list", GH), ("view", GH), ("status", GH)])),
        ("run", Sub(&[("list", GH), ("view", GH)])), ("release", Sub(&[("list", GH), ("view", GH)])),
        ("repo", Sub(&[("list", GH), ("view", GH)]))])),
    ("npm", Sub(&[("ls", NPM_LS), ("list", NPM_LS)])),
    ("pip", PIP),
    ("pip3", PIP),
    ("diskutil", Sub(&[("list", Any), ("info", Any), ("apfs", Sub(&[("list", Any)]))])),
    ("ufw", Sub(&[("status", Flags("", "", &[], 1))])),
    ("ipconfig", Sub(&[("getifaddr", Any), ("ifcount", Any), ("getsummary", Any)])),
    ("ip", Custom(ip)), ("defaults", Sub(&[("read", Any), ("domains", Any), ("find", Any)])),
    ("pmset", Sub(&[("-g", Any)])),
    ("scutil", Sub(&[("--dns", BARE), ("--proxy", BARE), ("--nwi", BARE), ("--get", Flags("", "", &[], 1))])),
];

#[rustfmt::skip]
const FD: Rule = Flags("0aFgHIiLlpsu1q", "cdeEjStT", &["--hidden", "--no-ignore", "--type", "--extension",
    "--exclude", "--max-depth", "--min-depth", "--exact-depth", "--glob", "--absolute-path", "--size",
    "--changed-within", "--changed-before", "--full-path", "--ignore-case", "--case-sensitive",
    "--fixed-strings", "--follow", "--print0", "--color", "--max-results", "--list-details", "--owner"], MANY);
#[rustfmt::skip]
const NPM_LS: Rule = Flags("agl", "", &["--all", "--depth", "--global", "--long", "--json", "--parseable",
    "--omit", "--link"], MANY);
#[rustfmt::skip]
const PIP: Rule = Sub(&[
    ("list", Flags("oul", "", &["--outdated", "--uptodate", "--user", "--local", "--editable", "--format",
        "--not-required", "--exclude"], MANY)),
    ("show", Flags("f", "", &["--files", "--verbose"], MANY)),
    ("freeze", Flags("l", "", &["--local", "--user", "--all", "--exclude"], 0)),
]);
#[rustfmt::skip]
const SYSTEMCTL: Rule = Flags("al", "nptu", &["--all", "--no-pager", "--user", "--type", "--state",
    "--failed", "--lines", "--full", "--property", "--quiet", "--plain", "--value", "--no-legend"], MANY);
#[rustfmt::skip]
const KUBECTL: Rule = Flags("Aw", "nolL", &["--all-namespaces", "--namespace", "--output", "--selector",
    "--watch", "--show-labels", "--sort-by", "--field-selector", "--no-headers", "--containers"], MANY);
// Not `-w`, which opens a browser, though for `gh run list` it is a workflow.
#[rustfmt::skip]
const GH: Rule = Flags("cdv", "RLsaABHSlqtjbeum", &["--repo", "--limit", "--state", "--assignee", "--author",
    "--base", "--head", "--search", "--label", "--json", "--jq", "--template", "--comments", "--draft",
    "--log", "--log-failed", "--verbose", "--job", "--branch", "--event", "--user", "--workflow", "--status",
    "--commit", "--milestone", "--mention", "--name-only", "--patch", "--color", "--required", "--attempt",
    "--exit-status", "--language", "--visibility", "--topic", "--source", "--fork"], MANY);

#[rustfmt::skip]
const GIT_LOG: Rule = Flags("0123456789abcDgimprstuwz", "nLSGUMCl", &["--oneline", "--graph", "--all",
    "--decorate", "--stat", "--shortstat", "--numstat", "--name-only", "--name-status", "--patch",
    "--no-patch", "--author", "--committer", "--grep", "--since", "--until", "--after", "--before",
    "--max-count", "--skip", "--format", "--pretty", "--abbrev-commit", "--date", "--follow", "--merges",
    "--no-merges", "--first-parent", "--reverse", "--cached", "--staged", "--word-diff", "--color-words",
    "--color", "--no-color", "--unified", "--diff-filter", "--branches", "--tags", "--remotes", "--summary",
    "--dirstat", "--no-decorate", "--topo-order", "--date-order", "--left-right", "--cherry-pick",
    "--ignore-all-space", "--ignore-space-change", "--no-renames", "--find-renames", "--merge-base",
    "--exit-code", "--quiet", "--check", "--no-ext-diff", "--minimal", "--patience", "--histogram",
    "--count", "--compact-summary", "--relative", "--no-index", "--show-signature", "--raw"], MANY);

#[rustfmt::skip]
const GIT: &[(&str, Rule)] = &[
    ("log", GIT_LOG), ("show", GIT_LOG), ("diff", GIT_LOG), ("rev-list", GIT_LOG),
    ("shortlog", Flags("sne", "", &["--summary", "--numbered", "--email", "--since", "--until", "--all", "--no-merges"], MANY)),
    ("status", Flags("sbvuz", "", &["--short", "--branch", "--porcelain", "--ignored", "--untracked-files", "--long", "--show-stash"], MANY)),
    ("branch", Flags("arv", "", &["--all", "--remotes", "--verbose", "--show-current", "--sort", "--format", "--merged", "--no-merged", "--list"], 0)),
    ("tag", Flags("ln", "", &["--list", "--sort", "--format"], 0)),
    ("remote", Custom(git_remote)),
    ("stash", Sub(&[("list", GIT_LOG), ("show", GIT_LOG)])),
    ("reflog", Flags("0123456789", "n", &["--oneline", "--all", "--date"], 0)),
    ("worktree", Sub(&[("list", Any)])), ("rev-parse", Any), ("ls-files", Any), ("ls-tree", Any),
    ("describe", Any), ("merge-base", Any), ("name-rev", Any), ("for-each-ref", Any),
    ("count-objects", Any), ("check-ignore", Any),
    ("blame", Flags("lstwfneMC", "L", &["--date", "--porcelain", "--show-email"], MANY)),
    ("grep", Flags("acEFhHiIlLnopPqvwz", "ABCem", &["--count", "--line-number", "--ignore-case", "--name-only", "--cached", "--untracked", "--heading", "--break"], MANY)),
    ("config", Sub(&[("--get", Any), ("--get-all", Any), ("--get-regexp", Any), ("--list", Any),
        ("-l", Any), ("list", Any), ("get", Any)])),
    ("--version", BARE), ("version", BARE),
];

/// Whether a program only reads, given these arguments.
pub fn read_only(name: &str, args: &[Word]) -> Check {
    if let [only] = args
        && only.fixed() == Some("--version")
        && crate::context::PROBED.contains(&name)
    {
        return Ok(());
    }
    match lookup(READ, name) {
        Some(rule) => apply(name, rule, args),
        None => Err(None),
    }
}

fn lookup<T>(table: &'static [(&str, T)], name: &str) -> Option<&'static T> {
    table.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
}

fn apply(name: &str, rule: &Rule, args: &[Word]) -> Check {
    match rule {
        Any => Ok(()),
        Custom(check) => check(args),
        Sub(subs) => {
            let (first, rest) = args.split_first().ok_or(None)?;
            let sub = first.fixed().ok_or(None)?;
            let (_, rule) = subs.iter().find(|(n, _)| *n == sub).ok_or(None)?;
            apply(&format!("{name} {sub}"), rule, rest)
        }
        Words(known) => {
            for w in args {
                if w.may_be_flag() {
                    return Err(Some(loose(name)));
                }
                if w.is_flag() && !w.fixed().is_some_and(|t| known.contains(&t)) {
                    return Err(Some(unknown_flag(name, &w.text)));
                }
                if w.text.contains("://") {
                    return Err(Some("uses the network".into()));
                }
            }
            Ok(())
        }
        Flags(short, valued, long, max) => {
            let mut operands = 0usize;
            let mut flags = true;
            for w in args {
                // To some versions options end at the first operand, and these
                // are more of them: `uniq a -c` writes `-c`.
                if flags && operands > 0 && w.is_flag() {
                    operands = operands.saturating_add(1);
                }
                if flags && w.fixed() == Some("--") {
                    flags = false;
                } else if flags && w.may_be_flag() {
                    return Err(Some(loose(name)));
                } else if flags && w.is_flag() {
                    if !flag_known(&w.text, short, valued, long) {
                        return Err(Some(unknown_flag(name, &w.text)));
                    }
                } else {
                    operands = operands.saturating_add(1);
                    if w.splits {
                        operands = MANY;
                    }
                }
            }
            if operands > *max {
                return Err(None);
            }
            Ok(())
        }
    }
}

fn flag_known(text: &str, short: &str, valued: &str, long: &[&str]) -> bool {
    if text.starts_with("--") {
        return long.contains(&text.split_once('=').map_or(text, |(f, _)| f));
    }
    for c in text.chars().skip(1) {
        if valued.contains(c) {
            return true;
        }
        if !short.contains(c) {
            return false;
        }
    }
    true
}

fn loose(name: &str) -> String {
    format!("a file name could pass for an option of `{name}`")
}

fn unknown_flag(name: &str, flag: &str) -> String {
    let flag: String = flag
        .split('=')
        .next()
        .unwrap_or(flag)
        .chars()
        .take(24)
        .collect();
    format!("hm does not know `{name} {flag}`")
}

fn command(args: &[Word]) -> Check {
    match args.first().and_then(Word::fixed) {
        Some("-v" | "-V") => Ok(()),
        _ => Err(None),
    }
}

/// `%n` writes to the variable named by its argument, and evaluates it.
fn printf(args: &[Word]) -> Check {
    let args = match args {
        [first, rest @ ..] if first.fixed() == Some("--") => rest,
        [first, ..] if first.is_flag() => return Err(None),
        _ => args,
    };
    let format = args.first().and_then(Word::fixed).ok_or(None)?;
    let mut parts = format.split('%').skip(1);
    while let Some(part) = parts.next() {
        if part.is_empty() {
            parts.next(); // `%%`: what follows is text
        } else if part
            .trim_start_matches(|c: char| !c.is_ascii_alphabetic() || "hlLjzt".contains(c))
            .starts_with('n')
        {
            return Err(None);
        }
    }
    Ok(())
}

/// `read` sets the variables it is given.
fn read(args: &[Word]) -> Check {
    for w in args {
        let text = w.fixed().ok_or(None)?;
        let fine = if w.is_flag() {
            // A name may be attached: `-aPATH`, `-raPATH`.
            let name = text.trim_start_matches(['-', 'e', 'r', 's']);
            let name = name.strip_prefix('a').unwrap_or_default();
            flag_known(text, "ers", "adinNptu", &[]) && (name.is_empty() || harmless_var(name))
        } else {
            harmless_var(text) || !text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        };
        if !fine || text.contains('[') {
            return Err(Some(format!("sets `{text}`")));
        }
    }
    Ok(())
}

/// `+…` is typed into it as keys, and `!` there runs a program.
fn less(args: &[Word]) -> Check {
    apply("less", &Flags("eEFgiIMNRsSX", "", &[], MANY), args)?;
    let keys = |w: &&Word| w.text.starts_with('+');
    let safe = |w: &Word| {
        let keys = &w.text[1..];
        matches!(keys, "F" | "G") || keys.chars().all(|c| c.is_ascii_digit())
    };
    match args.iter().filter(keys).all(safe) {
        true => Ok(()),
        false => Err(None),
    }
}

/// Only a plain name: Apple's `man` is a script that evaluates a path.
fn man(args: &[Word]) -> Check {
    apply("man", &Flags("afkw", "", &[], MANY), args)?;
    let plain = |c: char| c.is_ascii_alphanumeric() || "._+:-".contains(c);
    match args.iter().all(|w| w.text.chars().all(plain)) {
        true => Ok(()),
        false => Err(None),
    }
}

/// `L`, `P` and `I` take the next word, but the letters after them are still
/// options: `-Lo 2 x` writes `x`.
fn tree(args: &[Word]) -> Check {
    let rule = Flags(
        "adfghilpqrstuvxACDFJNSX",
        "LPI",
        &[
            "--du",
            "--dirsfirst",
            "--gitignore",
            "--noreport",
            "--prune",
            "--filelimit",
        ],
        MANY,
    );
    apply("tree", &rule, args)?;
    for w in args
        .iter()
        .filter(|w| w.is_flag() && !w.text.starts_with("--"))
    {
        if let Some((_, rest)) = w.text.split_once(['L', 'P', 'I'])
            && !rest.chars().all(|c| c.is_ascii_digit())
        {
            return Err(Some(unknown_flag("tree", &w.text)));
        }
    }
    Ok(())
}

fn ffprobe(args: &[Word]) -> Check {
    // What comes before a `:` is a protocol, with or without `//`.
    let input = |w: &Word| {
        if w.splits {
            return Err(Some(loose("ffprobe")));
        }
        let start = w.known_start();
        let unsure = !start.contains('/') && start != w.text;
        match unsure || start.split('/').next().is_some_and(|s| s.contains(':')) {
            true => Err(Some("may use the network".into())),
            false => Ok(()),
        }
    };
    let mut args = args.iter();
    while let Some(w) = args.next() {
        if w.may_be_flag() {
            return Err(Some(loose("ffprobe")));
        }
        match w.text.as_str() {
            "-i" => input(args.next().ok_or(None)?)?,
            "-v" | "-loglevel" | "-of" | "-print_format" | "-output_format" | "-show_entries"
            | "-select_streams" | "-read_intervals" => {
                if args.next().is_none_or(|v| v.splits) {
                    return Err(None);
                }
            }
            "-hide_banner" | "-show_format" | "-show_streams" | "-show_chapters"
            | "-show_frames" | "-show_packets" | "-count_frames" | "-count_packets"
            | "-sexagesimal" | "-pretty" => {}
            t if w.is_flag() => return Err(Some(unknown_flag("ffprobe", t))),
            _ => input(w)?,
        }
    }
    Ok(())
}

fn date(args: &[Word]) -> Check {
    let has = |f: &str| args.iter().any(|w| w.fixed() == Some(f));
    let mut keeps_clock = false;
    let mut args = args.iter();
    while let Some(w) = args.next() {
        keeps_clock |= w.fixed() == Some("-j");
        if w.may_be_flag() {
            return Err(None);
        }
        let ok = match w.text.as_str() {
            "-u" | "-R" | "-I" | "-j" | "-n" | "--utc" => true,
            // A value of its own, `-v -1d`, or attached, `-v-1d`.
            "-d" | "-r" | "-v" | "--date" | "--reference" => args.next().is_some(),
            "-f" => args.next().is_some() && has("-j"),
            t if t.starts_with("-I") || t.starts_with("-v") || t.starts_with("--iso-8601") => true,
            t if t.starts_with("--date=") || t.starts_with("--rfc-3339=") => true,
            t if t.starts_with('+') => true,
            // Anything else is a time to set the clock to, unless told not to.
            t => !t.starts_with('-') && keeps_clock,
        };
        if !ok {
            return Err(Some("may set the clock".into()));
        }
    }
    Ok(())
}

fn sysctl(args: &[Word]) -> Check {
    apply("sysctl", &Flags("aAdeNnohx", "", &[], MANY), args)?;
    match args
        .iter()
        .any(|w| w.fixed().is_none_or(|t| t.contains('=')))
    {
        true => Err(Some("changes kernel settings".into())),
        false => Ok(()),
    }
}

fn crontab(args: &[Word]) -> Check {
    match args.first().and_then(Word::fixed) {
        Some("-l") if args.len() == 1 => Ok(()),
        _ => Err(Some("changes scheduled jobs".into())),
    }
}

/// `ip addr`, `ip -br link show dev eth0`.
fn ip(args: &[Word]) -> Check {
    let mut words = args.iter().map(|w| w.fixed().ok_or(None));
    let mut object = None;
    for w in words.by_ref() {
        match w? {
            "-4" | "-6" | "-br" | "-brief" | "-c" | "-color" | "-s" | "-j" | "-json" => {}
            w => {
                object = Some(w);
                break;
            }
        }
    }
    let known = [
        "a", "addr", "address", "l", "link", "r", "route", "n", "neigh", "rule",
    ];
    if !object.is_some_and(|o| known.contains(&o)) {
        return Err(None);
    }
    match words.next().transpose()? {
        None | Some("show" | "list" | "ls" | "get") => Ok(()),
        Some(_) => Err(Some("changes the network setup".into())),
    }
}

fn unzip(args: &[Word]) -> Check {
    match args.first().and_then(Word::fixed) {
        Some("-l" | "-v" | "-Z" | "-Z1") => apply("unzip", &Flags("lvZ1", "", &[], MANY), args),
        _ => Err(Some("extracts files".into())),
    }
}

/// Listing only: `tar -tzf x.tgz`, `tar tf x.tar`.
fn tar(args: &[Word]) -> Check {
    let (first, rest) = args.split_first().ok_or(None)?;
    let mode = first.fixed().ok_or(None)?;
    let mode = mode.strip_prefix('-').unwrap_or(mode);
    if !mode.contains('t') || !mode.chars().all(|c| "tvzjJf".contains(c)) {
        return Err(Some("packs or extracts files".into()));
    }
    apply("tar", &Flags("vzjJf", "", &[], MANY), rest)?;
    // GNU tar takes `host:file` for a file on another machine.
    match rest.iter().any(|w| w.text.contains(':')) {
        true => Err(Some("uses the network".into())),
        false => Ok(()),
    }
}

#[rustfmt::skip]
const FIND_VALUED: &[&str] = &[
    "-name", "-iname", "-path", "-ipath", "-wholename", "-iwholename", "-regex", "-iregex", "-regextype",
    "-lname", "-ilname", "-type", "-xtype", "-size", "-mtime", "-mmin", "-atime", "-amin", "-ctime",
    "-cmin", "-newer", "-anewer", "-cnewer", "-maxdepth", "-mindepth", "-printf", "-user", "-group",
    "-perm", "-links", "-inum", "-samefile", "-fstype",
];
#[rustfmt::skip]
const FIND_ALONE: &[&str] = &[
    "-H", "-L", "-P", "-E", "-x", "-s", "-empty", "-print", "-print0", "-ls", "-prune", "-not", "-o",
    "-or", "-a", "-and", "-xdev", "-mount", "-depth", "-d", "-follow", "-true", "-false", "-readable",
    "-writable", "-executable", "-quit", "-nouser", "-nogroup", "-daystart", "!", "(", ")", ",",
];

fn find(args: &[Word]) -> Check {
    let mut args = args.iter();
    while let Some(w) = args.next() {
        if w.may_be_flag() {
            return Err(Some(loose("find")));
        }
        let t = w.text.as_str();
        if !w.is_flag() || FIND_ALONE.contains(&t) {
            continue;
        }
        let newer = t.starts_with("-newer") && t.len() == 8;
        if !newer && !FIND_VALUED.contains(&t) {
            return Err(Some(unknown_flag("find", t)));
        }
        // The value is find's whatever it looks like, if it is one word.
        if args.next().is_some_and(|v| v.splits) {
            return Err(Some(loose("find")));
        }
    }
    Ok(())
}

/// Whether the tests in front of an action of `find` leave most files out of
/// it. A `!` or an `-o` outside brackets may well do the opposite.
pub fn find_filters(tests: &[Word]) -> bool {
    let mut depth = 0;
    let mut filters = false;
    for (i, w) in tests.iter().enumerate() {
        let value = tests.get(i + 1).map_or("", |v| v.text.as_str());
        match w.text.as_str() {
            "(" => depth += 1,
            ")" => depth -= 1,
            "!" | "-not" => return false,
            "-o" | "-or" | "," if depth == 0 => return false,
            "-type" | "-xtype" | "-maxdepth" | "-mindepth" | "-printf" | "-regextype" => {}
            "-empty" => filters = true,
            t if t.starts_with("-newer") || FIND_VALUED.contains(&t) => {
                filters |= value.chars().any(|c| !"*./?".contains(c));
            }
            _ => {}
        }
    }
    filters
}

fn git(args: &[Word]) -> Check {
    let mut args = args;
    loop {
        match args {
            [f, rest @ ..] if matches!(f.fixed(), Some("--no-pager" | "-P")) => args = rest,
            [f, dir, rest @ ..] if f.fixed() == Some("-C") && !dir.splits => args = rest,
            _ => return apply("git", &Sub(GIT), args),
        }
    }
}

fn git_remote(args: &[Word]) -> Check {
    match args.first().map(Word::fixed) {
        None => Ok(()),
        Some(Some("get-url")) => Ok(()),
        Some(Some("-v" | "--verbose")) if args.len() == 1 => Ok(()),
        _ => Err(None),
    }
}

fn sed(args: &[Word]) -> Check {
    let mut scripts = vec![];
    let mut operands = vec![];
    let mut first = None;
    let mut it = args.iter();
    while let Some(w) = it.next() {
        if w.is_flag() && (w.text.starts_with("-i") || w.text.starts_with("--in-place")) {
            return Err(Some("edits files in place".into()));
        }
        match w.text.as_str() {
            "-e" | "--expression" => scripts.push(it.next().ok_or(None)?),
            "--quiet" | "--silent" | "--regexp-extended" | "--null-data" => {}
            t if w.is_flag() => {
                let cluster = t.strip_prefix('-').unwrap_or(t);
                if let Some(rest) = cluster.strip_suffix('e')
                    && rest.chars().all(|c| "nErsuz".contains(c))
                {
                    scripts.push(it.next().ok_or(None)?);
                } else if !cluster.chars().all(|c| "nErsuz".contains(c)) {
                    return Err(Some(unknown_flag("sed", t)));
                }
            }
            _ => {
                // The script to a sed whose options end here, whatever
                // `-e` comes after it.
                if scripts.is_empty() && operands.is_empty() {
                    first = Some(w);
                }
                operands.push(w);
            }
        }
    }
    scripts.extend(first.filter(|_| !scripts.is_empty()));
    if scripts.is_empty() && !operands.is_empty() {
        scripts.push(operands.remove(0));
    }
    if operands.iter().any(|w| w.may_be_flag()) {
        return Err(Some(loose("sed")));
    }
    let simple = |w: &&Word| w.fixed().is_some_and(|s| sed_prints(s).is_some());
    match !scripts.is_empty() && scripts.iter().all(simple) {
        true => Ok(()),
        false => Err(Some("hm cannot tell what this `sed` script does".into())),
    }
}

/// `Some` if a sed script only picks, edits and prints lines: no `w` or `e`,
/// as a command or a flag of `s`, and nothing else this does not know.
fn sed_prints(script: &str) -> Option<()> {
    let mut s = script.chars().peekable();
    // Up to the delimiter. Seds differ on whether `[/]` ends at the slash, and
    // a `]` that comes first in a bracket does not close it.
    fn section(s: &mut std::iter::Peekable<std::str::Chars>, end: char) -> Option<()> {
        let mut bracket = false;
        loop {
            match s.next()? {
                '\\' => _ = s.next()?,
                c if c == end => return (!bracket).then_some(()),
                '[' if bracket => match s.peek() {
                    // `[:space:]`, closed by its own `:]`.
                    Some(':') if end != ':' => {
                        s.next();
                        while s.next_if(char::is_ascii_lowercase).is_some() {}
                        if (s.next(), s.next()) != (Some(':'), Some(']')) {
                            return None;
                        }
                    }
                    Some(':' | '.' | '=') => return None,
                    _ => {}
                },
                '[' => {
                    bracket = true;
                    s.next_if_eq(&'^');
                    if s.peek() == Some(&']') {
                        return None;
                    }
                }
                ']' => bracket = false,
                _ => {}
            }
        }
    }
    loop {
        while s
            .next_if(|c| c.is_whitespace() || ";{}".contains(*c))
            .is_some()
        {}
        // The address.
        loop {
            match s.peek() {
                None => return Some(()),
                Some('/') => {
                    s.next();
                    section(&mut s, '/')?;
                    while s.next_if(|c| "IM".contains(*c)).is_some() {}
                }
                Some(c) if c.is_ascii_digit() || "$,~+! ".contains(*c) => _ = s.next(),
                Some('{') => {
                    s.next();
                    while s.next_if(|c| c.is_whitespace()).is_some() {}
                }
                Some(_) => break,
            }
        }
        match s.next()? {
            'p' | 'P' | 'd' | 'D' | 'n' | 'N' | 'g' | 'G' | 'h' | 'H' | 'x' | '=' | 'l' => {}
            'q' | 'Q' => while s.next_if(char::is_ascii_digit).is_some() {},
            c @ ('s' | 'y') => {
                let end = s
                    .next()
                    .filter(|d| !d.is_alphanumeric() && !"\\\n[]".contains(*d))?;
                section(&mut s, end)?;
                section(&mut s, end)?;
                while c == 's' && s.next_if(|c| "gpiI0123456789".contains(*c)).is_some() {}
            }
            _ => return None,
        }
        match s.peek() {
            None | Some(';' | '}' | '\n' | ' ') => {}
            Some(_) => return None,
        }
    }
}

fn awk(args: &[Word]) -> Check {
    let mut it = args.iter();
    let program = loop {
        let w = it.next().ok_or(None)?;
        if w.splits {
            return Err(Some(loose("awk")));
        }
        match w.text.as_str() {
            "-F" | "-v" => {
                if it.next().is_none_or(|v| v.splits) {
                    return Err(None);
                }
            }
            "--" => break it.next().ok_or(None)?,
            t if t.starts_with("-F") || t.starts_with("-v") => {}
            t if w.is_flag() => return Err(Some(unknown_flag("awk", t))),
            _ => break w,
        }
    };
    let unsure = || Some("hm cannot tell what this `awk` program does".to_owned());
    let code = program.fixed().ok_or_else(unsure)?;
    // By its text, strings included: `system`, a pipe, `getline`, gawk's `@`,
    // other input files, and a `>` once something has been printed can all
    // reach outside.
    let hides = ["system", "getline", "@", "ARGV", "SYMTAB", "\\\n"]
        .iter()
        .any(|s| code.contains(s));
    let pipes = code.replace("||", "").contains('|');
    let writes = code
        .find("print")
        .is_some_and(|at| code[at..].contains('>'));
    let network = it.any(|w| w.text.contains("/inet"));
    match hides || pipes || writes || network {
        true => Err(unsure()),
        false => Ok(()),
    }
}

// ---- Programs that do more than read ----

pub fn reason(table: &[(&str, &str)], name: &str) -> Option<String> {
    table
        .iter()
        .find(|(n, _)| {
            n.strip_suffix('*')
                .map_or(*n == name, |p| name.starts_with(p))
        })
        .map(|(_, why)| (*why).to_owned())
}

pub const FETCHERS: &[(&str, &str)] = &[
    ("curl", ""),
    ("wget", ""),
    ("aria2c", ""),
    ("nc", ""),
    ("ncat", ""),
    ("netcat", ""),
    ("socat", ""),
    ("scp", ""),
    ("sftp", ""),
];

/// Programs that run others as another user, root unless told otherwise.
pub const ROOT: &[(&str, &str)] = &[
    ("sudo", "runs as root"),
    ("doas", "runs as root"),
    ("pkexec", "runs as root"),
    ("run0", "runs as root"),
    ("su", "runs as another user"),
    ("runuser", "runs as another user"),
];

#[rustfmt::skip]
pub const DANGER: &[(&str, &str)] = &[
    ("dd", "writes raw data, to a disk if told to"),
    ("mkfs*", "formats a disk"), ("newfs*", "formats a disk"), ("mkswap", "formats a disk"),
    ("fdisk", "changes disk partitions"), ("gdisk", "changes disk partitions"),
    ("sgdisk", "changes disk partitions"), ("sfdisk", "changes disk partitions"),
    ("parted", "changes disk partitions"), ("gpart", "changes disk partitions"),
    ("diskutil", "changes disks"), ("wipefs", "wipes a disk"), ("blkdiscard", "wipes a disk"),
    ("hdparm", "changes disk settings"), ("cryptsetup", "changes disk encryption"),
    ("lvremove", "removes a volume"), ("vgremove", "removes a volume"), ("pvremove", "removes a volume"),
    ("zpool", "changes storage pools"), ("zfs", "changes file systems"),
    ("shred", "destroys files for good"), ("srm", "destroys files for good"),
    ("ufw", "changes the firewall"), ("iptables*", "changes the firewall"),
    ("ip6tables*", "changes the firewall"), ("nft", "changes the firewall"),
    ("pfctl", "changes the firewall"), ("firewall-cmd", "changes the firewall"),
    ("shutdown", "shuts the machine down"), ("reboot", "restarts the machine"),
    ("halt", "shuts the machine down"), ("poweroff", "shuts the machine down"),
    ("useradd", "changes user accounts"), ("userdel", "changes user accounts"),
    ("usermod", "changes user accounts"), ("passwd", "changes a password"),
    ("visudo", "changes who can become root"), ("dscl", "changes user accounts"),
    ("insmod", "loads code into the kernel"), ("modprobe", "loads code into the kernel"),
    ("rmmod", "removes code from the kernel"), ("nvram", "changes firmware settings"),
    ("csrutil", "changes system protection"), ("spctl", "changes system protection"),
    ("init", "restarts or stops the machine"), ("telinit", "restarts or stops the machine"),
    ("kexec", "starts another kernel"), ("efibootmgr", "changes how the machine starts"),
    ("nvme", "changes disks"), ("mdadm", "changes disks"), ("dmsetup", "changes disks"),
    ("asr", "overwrites a disk"), ("chpasswd", "changes a password"),
    ("adduser", "changes user accounts"), ("deluser", "changes user accounts"),
];

/// Programs that are only dangerous with one of these words.
#[rustfmt::skip]
const DANGER_WITH: &[(&str, &[&str], &str)] = &[
    ("systemctl", &["poweroff", "halt"], "shuts the machine down"),
    ("systemctl", &["reboot", "soft-reboot", "kexec", "rescue", "emergency"], "restarts the machine"),
    ("machinectl", &["shell"], "runs as root"),
    ("docker", &["--privileged"], "gives a container control of the machine"),
    ("podman", &["--privileged"], "gives a container control of the machine"),
];

pub fn danger_with(name: &str, args: &[Word]) -> Option<String> {
    DANGER_WITH
        .iter()
        .find(|(n, words, _)| *n == name && args.iter().any(|w| words.contains(&w.text.as_str())))
        .map(|(.., why)| (*why).to_owned())
}

#[rustfmt::skip]
const WRITES: &[(&str, &str)] = &[
    ("rm", "deletes files"), ("rmdir", "deletes folders"), ("unlink", "deletes files"),
    ("trash", "moves files to the trash"), ("mv", "moves or renames files"), ("cp", "copies files"),
    ("rsync", "copies files, maybe to another machine"), ("install", "copies files"),
    ("ln", "makes links"), ("mkdir", "makes folders"), ("touch", "makes files or changes their dates"),
    ("mktemp", "makes a temporary file"), ("truncate", "changes the size of files"),
    ("split", "writes files"), ("tee", "writes files"),
    ("chmod", "changes permissions"), ("chown", "changes who owns files"),
    ("chgrp", "changes who owns files"), ("xattr", "may change file attributes"),
    ("kill", "stops processes"), ("pkill", "stops processes"), ("killall", "stops processes"),
    ("curl", "uses the network"), ("wget", "downloads files"), ("scp", "copies files between machines"),
    ("sftp", "uses the network"), ("ping", "uses the network"), ("dig", "uses the network"),
    ("nslookup", "uses the network"), ("host", "uses the network"), ("nc", "uses the network"),
    ("traceroute", "uses the network"), ("ffmpeg", "writes media files"),
    ("zip", "writes an archive"), ("gzip", "replaces files"), ("gunzip", "replaces files"),
    ("make", "runs a build"), ("open", "opens something"), ("pbcopy", "changes the clipboard"),
    ("export", "changes the shell's variables"), ("alias", "changes the shell"),
    ("set", "changes the shell"), ("trap", "changes the shell"),
];

#[rustfmt::skip]
const SUB_WRITES: &[(&str, &str)] = &[
    ("git push", "changes the remote repository"), ("git clean", "deletes untracked files"),
    ("git reset", "can throw work away"), ("git checkout", "can throw work away"),
    ("git restore", "can throw work away"), ("git rebase", "rewrites history"),
    ("git commit", "makes a commit"), ("git pull", "changes the working tree"),
    ("git fetch", "uses the network"), ("git clone", "downloads a repository"),
    ("brew install", "installs software"), ("brew uninstall", "removes software"),
    ("brew upgrade", "upgrades software"), ("npm install", "installs software"),
    ("pip install", "installs software"), ("pip3 install", "installs software"),
    ("cargo install", "installs software"), ("apt install", "installs software"),
];

/// Why a known program is not read-only here, better than "does not know".
pub fn write_reason(name: &str, args: &[Word]) -> Option<String> {
    let sub = args.first().and_then(Word::fixed);
    reason(WRITES, name).or_else(|| {
        let full = format!("{name} {}", sub?);
        reason(SUB_WRITES, &full).or_else(|| {
            let known = matches!(lookup(READ, name), Some(Sub(_))) || name == "git";
            (known && !full.contains(" -")).then(|| format!("hm does not know `{full}`"))
        })
    })
}

pub fn recursive(args: &[Word]) -> bool {
    args.iter().any(|w| {
        let t = w.text.as_str();
        // GNU programs take any start of a long option.
        (t.len() > 2 && "--recursive".starts_with(t))
            || (t.starts_with('-') && !t.starts_with("--") && t.contains(['r', 'R']))
    })
}

const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "eval"];

pub fn is_shell(name: &str) -> bool {
    SHELLS.contains(&name)
}

/// Which argument of a shell is a command line.
pub enum Code {
    At(usize),
    /// It runs a file, or what it reads.
    None,
    /// It was given `-c` in a way that hm does not know.
    Unclear,
}

/// The code after `-c` is the first argument that is not an option, and not
/// always the next one: `bash -c -- 'ls'`, `bash -co pipefail 'ls'`.
pub fn shell_code(args: &[Word]) -> Code {
    // Those of bash. Another shell may have more, that take a word.
    const FLAGS: &str = "abcefhiklmnprstuvxBCDEHPTOo";
    const LONG: &[&str] = &[
        "--login",
        "--noediting",
        "--noprofile",
        "--norc",
        "--posix",
        "--restricted",
        "--verbose",
    ];
    let mut inline = false;
    let mut clear = true;
    let mut i = 0;
    while let Some(w) = args.get(i) {
        let t = w.text.as_str();
        i += match t {
            "-" | "--" => {
                i += 1;
                break;
            }
            "--rcfile" | "--init-file" => 2,
            _ if t.starts_with("--") => {
                clear &= LONG.contains(&t);
                1
            }
            _ if t.len() > 1 && t.starts_with(['-', '+']) => {
                let flags = &t[1..];
                inline |= flags.contains('c');
                clear &= flags.chars().all(|c| FLAGS.contains(c));
                1 + flags.matches(['o', 'O']).count()
            }
            _ => break,
        };
        clear &= w.fixed().is_some();
    }
    match args.get(i) {
        _ if clear && !inline => Code::None,
        Some(w) if clear && !w.may_be_flag() => Code::At(i),
        _ => Code::Unclear,
    }
}

pub fn interprets(name: &str) -> bool {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let others = [
        "source",
        "python",
        "perl",
        "ruby",
        "node",
        "php",
        "lua",
        "osascript",
        "fish",
        "deno",
        "bun",
        "Rscript",
        "pypy",
        "tclsh",
    ];
    name == "." || is_shell(base) || others.contains(&base)
}

/// How a program takes the program it runs.
pub struct Wrapper {
    /// Its own flags that take the next word.
    valued: &'static str,
    /// Its operands before the program.
    skip: usize,
    /// Adds nothing of its own, but for its flags: `command ls` is `ls`.
    pub transparent: bool,
}

#[rustfmt::skip]
const WRAPPERS: &[(&str, &str, usize)] = &[
    ("sudo", "ughpCTrtRDU", 0), ("doas", "uC", 0), ("pkexec", "", 0), ("run0", "", 0), ("su", "", 0),
    ("xargs", "adEIJLnPRSs", 0), ("parallel", "jNIaS", 0), ("env", "uCP", 0), ("nohup", "", 0),
    ("nice", "n", 0), ("ionice", "cnp", 0), ("timeout", "ks", 1), ("gtimeout", "ks", 1),
    ("stdbuf", "ioe", 0), ("gstdbuf", "ioe", 0), ("watch", "n", 0), ("caffeinate", "tw", 0),
    ("setsid", "", 0), ("flock", "wE", 1), ("exec", "a", 0), ("coproc", "", 0), ("chroot", "", 1),
    ("strace", "opeP", 0), ("entr", "", 0), ("unbuffer", "", 0), ("systemd-run", "pu", 0),
    ("busybox", "", 0), ("runuser", "ugGs", 0),
    ("ssh", "BbcDEeFIiJLlmOopQRSWw", 1),
];

pub fn wrapper(name: &str) -> Option<Wrapper> {
    if ["command", "builtin", "time", "noglob", "nocorrect"].contains(&name) {
        return Some(Wrapper {
            valued: if name == "time" { "of" } else { "" },
            skip: 0,
            transparent: true,
        });
    }
    let (_, valued, skip) = WRAPPERS.iter().find(|(n, ..)| *n == name)?;
    Some(Wrapper {
        valued,
        skip: *skip,
        transparent: false,
    })
}

/// Whether these arguments of `command`, `time` and the like leave it adding
/// nothing of its own. `/usr/bin/time -o x` writes a file.
pub fn adds_nothing(args: &[Word]) -> bool {
    args.iter()
        .all(|w| matches!(w.fixed(), Some("-p" | "-l" | "-h")))
}

impl Wrapper {
    /// Where the inner program is in the arguments.
    pub fn inner(&self, args: &[Word]) -> Option<usize> {
        let mut skip = self.skip;
        let mut i = 0;
        while let Some(w) = args.get(i) {
            if w.is_flag() {
                let last = w.text.chars().last().unwrap_or(' ');
                if !w.text.starts_with("--") && w.text.len() == 2 && self.valued.contains(last) {
                    i += 1;
                }
            } else if self.transparent {
                return Some(i);
            } else if skip > 0 {
                skip -= 1;
            } else if !w.text.contains('=')
                && !w
                    .text
                    .chars()
                    .all(|c| c.is_ascii_digit() || "{}%".contains(c))
            {
                return Some(i);
            }
            i += 1;
        }
        None
    }
}

/// How `xargs` is used.
pub struct Xargs {
    /// Where the program it runs is in the arguments, or their end if there
    /// is none: then it runs `echo`.
    pub program: usize,
    /// The text it replaces with each item, `-I {}`. Without one it adds the
    /// items at the end.
    pub gap: Option<String>,
}

/// `None` for any use this does not know in every version of `xargs`.
pub fn xargs(args: &[Word]) -> Option<Xargs> {
    let mut gap = None;
    let mut counts = false;
    let mut i = 0;
    while let Some(w) = args.get(i) {
        let text = w.fixed()?;
        if !w.is_flag() {
            break;
        }
        i += 1;
        if text == "--" {
            break;
        }
        if let Some(long) = text.strip_prefix("--") {
            match long.split_once('=').unwrap_or((long, "")) {
                ("null" | "no-run-if-empty" | "verbose", "") => {}
                ("max-args" | "max-lines", v) if !v.is_empty() => counts = true,
                ("max-procs" | "delimiter", v) if !v.is_empty() => {}
                _ => return None,
            }
            continue;
        }
        for (at, c) in text.char_indices().skip(1) {
            if "0rtx".contains(c) {
                continue;
            }
            if !"nLPsdaEI".contains(c) {
                return None;
            }
            // The rest of the word is the value, or else the next word is.
            let value = match &text[at + 1..] {
                "" => {
                    i += 1;
                    args.get(i - 1)?.fixed()?
                }
                rest => rest,
            };
            match c {
                'I' if gap.is_some() => return None,
                'I' => gap = Some(value.to_owned()),
                'n' | 'L' => counts = true,
                _ => {}
            }
            break;
        }
    }
    if let Some(gap) = &gap {
        // Versions differ on which of `-I` and `-n` wins. A `/` or `-` as the
        // gap could make an option of what looks like a path.
        let plain = |c: char| c.is_ascii_alphanumeric() || "{}%@_".contains(c);
        if counts || gap.is_empty() || !gap.chars().all(plain) {
            return None;
        }
    }
    Some(Xargs { program: i, gap })
}

/// Lower-case names that mean something to a shell or to other programs.
#[rustfmt::skip]
const SPECIAL_VARS: &[&str] = &[
    "path", "fpath", "cdpath", "mailpath", "manpath", "module_path", "fignore", "watch", "psvar",
    "prompt", "histchars", "argv", "status", "pipestatus", "options", "aliases", "galiases",
    "saliases", "functions", "commands", "builtins", "parameters", "widgets", "keymaps", "signals",
    "dirstack", "nameddirs", "zsh_scheduled_events", "command_not_found_handler",
    "http_proxy", "https_proxy", "ftp_proxy", "all_proxy", "no_proxy",
];

/// Whether setting a variable changes nothing but the variable.
pub fn harmless_var(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !name.starts_with("_hm")
        && !name.starts_with("dis_")
        && !name.ends_with("_functions")
        && !SPECIAL_VARS.contains(&name)
}
