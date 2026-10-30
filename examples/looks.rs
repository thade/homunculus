//! Throwaway gallery of menu looks. Not wired into the real menu: it prints
//! the gutter layout with a face floating to the right of the body, no
//! closing rule, in a couple of hand spacings.
//!
//!     cargo run --example looks
//!     cargo run --example looks -- read     (badge colours for a read-only tier)

use std::env;

// ANSI, kept raw so the escapes are visible in the source.
const R: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GRAY: &str = "\x1b[90m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";
const MAGENTA: &str = "\x1b[35m";

struct Look {
    command: &'static str,
    badge: &'static str,
    badge_colour: &'static str,
    warnings: &'static [&'static str],
    run_key: &'static str,
}

/// Column the face sits at, from the start of the body text.
const FACE_AT: usize = 54;

fn width(s: &str) -> usize {
    // Good enough for a gallery: strip escapes, count chars.
    let mut n = 0;
    let mut in_esc = false;
    for c in s.chars() {
        match (in_esc, c) {
            (true, 'm') => in_esc = false,
            (true, _) => {}
            (false, '\x1b') => in_esc = true,
            (false, _) => n += 1,
        }
    }
    n
}

/// `y run` with a coloured key and a dim label.
fn key(k: &str, label: &str) -> String {
    format!("{BOLD}{CYAN}{k}{R} {DIM}{label}{R}")
}

fn hints(run_key: &str) -> String {
    [
        key(run_key, "run"),
        key("r", "refine"),
        key("?", "explain"),
        key("c", "copy"),
        key("⇥", "prompt"),
        key("q", "quit"),
    ]
    .join("  ")
}

fn title(name: &str, note: &str) {
    println!("\n{DIM}{name}  {GRAY}{note}{R}\n");
}

/// Where the mascot goes beside the body.
#[derive(Clone, Copy)]
enum At {
    /// A fixed column from the start of the body text.
    Column(usize),
    /// A few columns past the longest body row.
    NearText,
}

/// Four rows: command, badge and warnings, a blank, hints. `mascot` is
/// drawn beside the body with its top row on body row `top`.
fn gutter(l: &Look, mascot: Option<(&[&str], usize, At)>) {
    let bar = format!(" {}▌{R} ", l.badge_colour);
    let mut notes: Vec<String> = vec![format!("{}{}{R}", l.badge_colour, l.badge)];
    notes.extend(l.warnings.iter().map(|w| format!("{YELLOW}{w}{R}")));
    let rows = [
        format!("{BOLD}{}{R}", l.command),
        notes.join(&format!("{GRAY} · {R}")),
        String::new(),
        hints(l.run_key),
    ];
    let col = match mascot {
        Some((_, _, At::Column(c))) => c,
        Some((_, _, At::NearText)) => rows.iter().map(|r| width(r)).max().unwrap_or(0) + 3,
        None => 0,
    };
    for (i, row) in rows.iter().enumerate() {
        let tail = mascot
            .and_then(|(m, top, _)| i.checked_sub(top).and_then(|j| m.get(j)))
            .map(|s| format!("{MAGENTA}{s}{R}"));
        match tail {
            Some(t) => {
                let gap = col.saturating_sub(width(row));
                println!("{bar}{row}{}{t}", " ".repeat(gap));
            }
            None => println!("{bar}{row}"),
        }
    }
}

/// Mascot candidates: a name and two or three rows, each at most six wide.
const MASCOTS: &[(&str, &[&str])] = &[
    // Hands
    ("current", &["◔ ◔", "m  m"]),
    ("knuckles", &["◔ ◔", "n  n"]),
    ("paws", &["◔ ◔", "ω  ω"]),
    ("tiny hands", &["◔ ◔", "w  w"]),
    ("gripping", &["◔ ◔", "╯  ╰"]),
    ("elbows", &["◔ ◔", "┘  └"]),
    // Mouths
    ("smile", &["◔ ◔", " ‿ "]),
    ("cat", &["◕ ◕", " ω "]),
    ("hmm", &["◔ ◔", " ─ "]),
    ("oh", &["◉ ◉", " o "]),
    ("frown", &["ಠ ಠ", " ︵ "]),
    ("content", &["◠ ◠", " ᵕ "]),
    // Ears and brows
    ("ears", &["∩ ∩", "◔ ◔"]),
    ("bear", &["ʕ◔ ◔ʔ", "  ω"]),
    ("brows", &["︿ ︿", "◔ ◔"]),
    ("antenna", &[" ╻", "◔ ◔"]),
    ("horns", &["╻   ╻", " ◔ ◔"]),
    ("hood", &["╭───╮", " ◔ ◔"]),
    // Bodies
    ("ghost", &["╭◔ ◔╮", "╰┬┬┬╯"]),
    ("blob", &["╭───╮", "│◔ ◔│", "╰───╯"]),
    ("peeker", &["╭───╮", "│◔ ◔│", "m   m"]),
    ("robot", &["┌───┐", "│◔ ◔│", "└┬─┬┘"]),
    ("sprout", &["  ❀", "◔ ◔", "m  m"]),
    ("tophat", &["▗▄▄▖", "◔ ◔", "m  m"]),
    // One-liners
    ("inline", &["ʘ‿ʘ"]),
    ("cat sit", &["ᓚᘏᗢ"]),
    ("sparkle", &["✦‿✦"]),
    ("snoot", &["◔ ◡ ◔"]),
];

fn mascots() {
    title("mascots", "candidates, three or four to a row");
    const PER_ROW: usize = 4;
    const CELL: usize = 16;
    for group in MASCOTS.chunks(PER_ROW) {
        let rows = group.iter().map(|(_, r)| r.len()).max().unwrap_or(0);
        for i in 0..rows {
            let mut line = String::from("  ");
            for (_, r) in group {
                let s = r.get(i).copied().unwrap_or("");
                line.push_str(&format!("{MAGENTA}{s}{R}"));
                line.push_str(&" ".repeat(CELL.saturating_sub(width(s))));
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
    if env::args().nth(1).as_deref() == Some("mascots") {
        mascots();
        return;
    }
    let read = env::args().nth(1).as_deref() == Some("read");
    let l = if read {
        Look {
            command: "ls -la ~/Movies | sort -k5 -n",
            badge: "✓ read-only",
            badge_colour: GREEN,
            warnings: &[],
            run_key: "⏎",
        }
    } else {
        Look {
            command: "rm -rf build",
            badge: "⚠ risk unknown",
            badge_colour: YELLOW,
            warnings: &["destructive"],
            run_key: "y",
        }
    };
    const GHOST: &[&str] = &["╭◔ ◔╮", "╰┬┬┬╯"];
    const HORNS: &[&str] = &["╻   ╻", " ◔ ◔"];
    for (name, m) in [("ghost", GHOST), ("horns", HORNS)] {
        title(&format!("{name}, top"), "beside the command and badge rows");
        gutter(&l, Some((m, 0, At::Column(FACE_AT))));
        title(&format!("{name}, middle"), "beside the badge and blank rows");
        gutter(&l, Some((m, 1, At::Column(FACE_AT))));
        title(&format!("{name}, bottom"), "beside the blank and hints rows");
        gutter(&l, Some((m, 2, At::Column(FACE_AT))));
        title(&format!("{name}, near text"), "middle rows, a few columns past the longest row");
        gutter(&l, Some((m, 1, At::NearText)));
    }
    title("blank", "no mascot");
    gutter(&l, None);
    title("blank, read-only", "no mascot, the other tier");
    gutter(
        &Look {
            command: "ls -la ~/Movies | sort -k5 -n",
            badge: "✓ read-only",
            badge_colour: GREEN,
            warnings: &[],
            run_key: "⏎",
        },
        None,
    );
    println!();
}
