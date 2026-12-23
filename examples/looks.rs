//! Throwaway gallery of menu looks, drawn by the real `render`, so what it
//! shows is what `hm` shows. Default mode walks the states: every tier, a
//! command with placeholders, the lines that follow a keypress, a long
//! command, a tall one, and the whole thing without colour.
//!
//!     cargo run --example looks
//!     cargo run --example looks -- mascots    (mascot candidates, kept for later)

use std::env;

use homunculus::model::{Proposal, Tier};
use homunculus::ui::{Style, Terminal, Tty, explain, note, render};

/// The terminal's width, as the real menu would ask for it.
fn width() -> usize {
    Tty::open().map_or(80, |t| t.width())
}

/// Its height, likewise.
fn height() -> usize {
    Tty::open().map_or(24, |t| t.height())
}

/// `render` at the terminal's width and height.
fn render_(p: &Proposal, tier: Option<Tier>, st: Style) -> String {
    render(p, tier, st, width(), height())
}

const R: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const GRAY: &str = "\x1b[90m";
const MAGENTA: &str = "\x1b[35m";

fn title(name: &str, note: &str) {
    println!("\n{DIM}{name}  {GRAY}{note}{R}\n");
}

fn proposal(command: &str, warnings: &[&str], placeholders: &[&str]) -> Proposal {
    Proposal {
        command: command.into(),
        explanation: "removes the build directory and everything in it".into(),
        warnings: warnings.iter().map(|s| s.to_string()).collect(),
        placeholders: placeholders.iter().map(|s| s.to_string()).collect(),
    }
}

/// Lines the menu writes after a keypress, through the menu's own `note`,
/// for a state the gallery cannot reach without a keyboard. The words are
/// retyped here; the indent and style are not.
fn after(lines: &[&str]) {
    for l in lines {
        println!("{}", note(Style::new(true), l, width()));
    }
}

fn states() {
    let st = Style::new(true);
    let rm = proposal("rm -rf build", &["destructive"], &[]);
    let sudo = proposal(
        "sudo rm -rf /var/log/old",
        &["destructive", "needs root"],
        &[],
    );

    title("read-only", "Enter runs");
    print!(
        "{}",
        render_(
            &proposal("ls -la ~/Movies | sort -k5 -n", &[], &[]),
            Some(Tier::Read),
            st
        )
    );

    title("writes locally", "Enter runs, yellow bar");
    print!(
        "{}",
        render_(
            &proposal("mkdir -p build/out", &[], &[]),
            Some(Tier::WriteLocal),
            st
        )
    );

    title("write-wide", "needs y");
    print!("{}", render_(&rm, Some(Tier::WriteWide), st));

    title("privileged", "needs y then a typed yes; red bar");
    print!("{}", render_(&sudo, Some(Tier::Privileged), st));

    title("unknown", "no parser yet: rounds up to y");
    print!("{}", render_(&rm, None, st));

    title(
        "placeholders",
        "Enter hands to the prompt; the fill-in row lists the gaps",
    );
    print!(
        "{}",
        render_(
            &proposal("ssh <user>@<host>", &[], &["user", "host"]),
            None,
            st
        )
    );

    title(
        "after ?",
        "the explanation, indented under the body and wrapped",
    );
    let wordy = Proposal {
        explanation: "removes the build directory and everything in it, which the next build \
                      recreates from scratch; nothing under version control is touched"
            .into(),
        ..rm.clone()
    };
    print!("{}", render_(&wordy, None, st));
    print!("{}", explain(&wordy, st, width()));

    title("after Enter on an unknown tier", "the refusal is dim");
    print!("{}", render_(&rm, None, st));
    after(&["this command needs y to run"]);

    title(
        "privileged, y then a wrong answer",
        "prompt, then the refusal",
    );
    print!("{}", render_(&sudo, Some(Tier::Privileged), st));
    after(&["type yes to run: no", "not run"]);

    title("after r", "the refine prompt");
    print!("{}", render_(&rm, None, st));
    after(&["refine: "]);

    title(
        "long command",
        "wrapped at the terminal's width, the bar follows",
    );
    let long = proposal(
        "find . -name '*.log' -mtime +30 -not -path './node_modules/*' -not -path './target/*' -print0 | xargs -0 rm -v",
        &["deletes files older than 30 days, which cannot be undone without a backup"],
        &[],
    );
    print!("{}", render_(&long, Some(Tier::WriteLocal), st));

    title(
        "narrow terminal",
        "the same at 48 columns: hints wrap between keys",
    );
    print!(
        "{}",
        render(&long, Some(Tier::WriteLocal), st, 48, height())
    );

    title(
        "cut word",
        "48 columns: a URL wider than the line is cut, marked, and glues back",
    );
    let url = proposal(
        "curl -fsSL https://releases.example.com/downloads/v2.14.0/installer-linux-x86_64.tar.gz | tar xz",
        &["runs whatever the archive contains"],
        &[],
    );
    print!("{}", render(&url, None, st, 48, height()));

    title("very narrow", "32 columns: the hints go three to a row");
    print!(
        "{}",
        render(&sudo, Some(Tier::Privileged), st, 32, height())
    );

    title(
        "multi-line command",
        "a row per line, the indent kept; a run of blank lines is one counted row",
    );
    let script = proposal(
        "for f in *.log; do\n    gzip -k \"$f\"\n\n\n\n    mv \"$f.gz\" archive/\ndone",
        &[],
        &[],
    );
    print!("{}", render_(&script, Some(Tier::WriteLocal), st));

    title(
        "tall command",
        "thirty lines drawn in 14 rows: the first and last lines stay, the fold and the badge count",
    );
    let mut lines = vec!["rm -rf ~/work".to_owned()];
    lines.extend((2..30).map(|i| format!("echo step {i}")));
    lines.push("echo done".to_owned());
    let tall = proposal(&lines.join("\n"), &["destructive"], &[]);
    print!("{}", render(&tall, Some(Tier::WriteWide), st, width(), 14));

    title("no colour", "NO_COLOR or TERM=dumb: the same rows, plain");
    print!(
        "{}",
        render_(&sudo, Some(Tier::Privileged), Style::new(false))
    );
    println!();
}

/// Mascot candidates: a name and two or three rows, each at most six wide.
const MASCOTS: &[(&str, &[&str])] = &[
    ("current", &["◔ ◔", "m  m"]),
    ("knuckles", &["◔ ◔", "n  n"]),
    ("paws", &["◔ ◔", "ω  ω"]),
    ("tiny hands", &["◔ ◔", "w  w"]),
    ("gripping", &["◔ ◔", "╯  ╰"]),
    ("elbows", &["◔ ◔", "┘  └"]),
    ("smile", &["◔ ◔", " ‿ "]),
    ("cat", &["◕ ◕", " ω "]),
    ("hmm", &["◔ ◔", " ─ "]),
    ("oh", &["◉ ◉", " o "]),
    ("frown", &["ಠ ಠ", " ︵ "]),
    ("content", &["◠ ◠", " ᵕ "]),
    ("ears", &["∩ ∩", "◔ ◔"]),
    ("bear", &["ʕ◔ ◔ʔ", "  ω"]),
    ("brows", &["︿ ︿", "◔ ◔"]),
    ("antenna", &[" ╻", "◔ ◔"]),
    ("horns", &["╻   ╻", " ◔ ◔"]),
    ("hood", &["╭───╮", " ◔ ◔"]),
    ("ghost", &["╭◔ ◔╮", "╰┬┬┬╯"]),
    ("blob", &["╭───╮", "│◔ ◔│", "╰───╯"]),
    ("peeker", &["╭───╮", "│◔ ◔│", "m   m"]),
    ("robot", &["┌───┐", "│◔ ◔│", "└┬─┬┘"]),
    ("sprout", &["  ❀", "◔ ◔", "m  m"]),
    ("tophat", &["▗▄▄▖", "◔ ◔", "m  m"]),
    ("inline", &["ʘ‿ʘ"]),
    ("cat sit", &["ᓚᘏᗢ"]),
    ("sparkle", &["✦‿✦"]),
    ("snoot", &["◔ ◡ ◔"]),
];

fn mascots() {
    title("mascots", "candidates, four to a row");
    const PER_ROW: usize = 4;
    const CELL: usize = 16;
    for group in MASCOTS.chunks(PER_ROW) {
        let rows = group.iter().map(|(_, r)| r.len()).max().unwrap_or(0);
        for i in 0..rows {
            let mut line = String::from("  ");
            for (_, r) in group {
                let s = r.get(i).copied().unwrap_or("");
                line.push_str(&format!("{MAGENTA}{s}{R}"));
                line.push_str(&" ".repeat(CELL.saturating_sub(s.chars().count())));
            }
            println!("{line}");
        }
        let mut line = String::from("  ");
        for (name, _) in group {
            line.push_str(&format!("{GRAY}{name}{R}"));
            line.push_str(&" ".repeat(CELL.saturating_sub(name.chars().count())));
        }
        println!("{line}\n");
    }
}

fn main() {
    match env::args().nth(1).as_deref() {
        Some("mascots") => mascots(),
        _ => states(),
    }
}
