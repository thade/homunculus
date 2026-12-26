//! The context bundle: what every request sends alongside the request.
//! Minimal for now: cwd, a truncated listing, a one-line host description and
//! which common tools are installed. git, disk, host.md and practices.md come
//! with milestone 4.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::model::Context;

/// Entries shown from the current directory before "…".
const LS_LIMIT: usize = 60;

/// Tools worth telling the model about: common, not part of every system, and
/// likely to be the right answer to some request. The order is the order in the
/// prompt, so keep it stable. Names differ by system, hence both `fd` and
/// Debian's `fdfind`, and the GNU tools under their Homebrew names.
#[rustfmt::skip]
pub const PROBED: &[&str] = &[
    // media and documents
    "ffmpeg", "ffprobe", "magick", "yt-dlp", "exiftool", "pandoc", "pdftotext",
    // search and data
    "rg", "fd", "fdfind", "fzf", "tree", "jq", "yq", "sqlite3", "psql",
    // network, archives, sync
    "curl", "wget", "rsync", "7z", "zstd", "nmap",
    // development
    "git", "gh", "docker", "podman", "kubectl", "python3", "uv", "node", "npm", "cargo", "go",
    // system
    "brew", "apt", "dnf", "pacman", "systemctl", "ufw", "parallel", "trash", "gsed", "gdate",
];

pub fn build() -> anyhow::Result<Context> {
    let cwd = std::env::current_dir()?;
    Ok(Context {
        host: host(),
        ls: listing(&cwd),
        tools: installed(PROBED, &std::env::var_os("PATH").unwrap_or_default()),
        cwd,
        ..Default::default()
    })
}

/// Until host.md exists: OS, architecture and coreutils flavour.
fn host() -> String {
    let flavour = match std::env::consts::OS {
        "macos" | "freebsd" | "openbsd" | "netbsd" => "BSD coreutils",
        "linux" => "GNU coreutils",
        _ => "unknown coreutils",
    };
    format!(
        "{} {}, {flavour}",
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

/// Those of `names` that are an executable file in a directory on `path`.
pub(crate) fn installed(names: &[&str], path: &OsStr) -> Vec<String> {
    // Dead entries are dropped first: under an automounter (`/home` on macOS)
    // every look inside one costs milliseconds, and there are many names.
    let dirs: Vec<_> = std::env::split_paths(path)
        .filter(|dir| dir.is_dir())
        .collect();
    let runs = |p: &Path| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    names
        .iter()
        .filter(|name| dirs.iter().any(|dir| runs(&dir.join(name))))
        .map(|&name| name.to_owned())
        .collect()
}

/// A name or a path with its line breaks and other control characters written
/// out, `\n`: it is one line of the prompt, and not several.
pub fn one_line(name: &str) -> String {
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if breaks(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// Names only, sorted, directories marked with `/`, dotfiles included,
/// cut at `LS_LIMIT`. Unreadable directory → empty string.
fn listing(dir: &Path) -> String {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return String::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| {
            let mut name = one_line(&e.file_name().to_string_lossy());
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                name.push('/');
            }
            name
        })
        .collect();
    names.sort_unstable();
    let total = names.len();
    names.truncate(LS_LIMIT);
    let mut out = names.join("\n");
    if total > LS_LIMIT {
        out.push_str(&format!("\n… ({} more)", total - LS_LIMIT));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_marks_dirs_and_truncates() {
        let tmp = std::env::temp_dir().join(format!("hm-ctx-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("0sub")).unwrap();
        for i in 0..(LS_LIMIT + 2) {
            std::fs::write(tmp.join(format!("f{i:03}")), "").unwrap();
        }
        let out = listing(&tmp);
        assert!(out.contains("0sub/"));
        assert!(out.ends_with("… (3 more)"), "{out}");
        assert_eq!(out.lines().count(), LS_LIMIT + 1);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn a_name_is_one_line() {
        assert_eq!(one_line("a\n# b\u{2028}\u{1b}"), "a\\n# b\\u{2028}\\u{1b}");
        assert_eq!(one_line("é `b` \\ 日.txt"), "é `b` \\ 日.txt");
    }

    #[test]
    fn installed_means_an_executable_file_on_the_path() {
        let tmp = std::env::temp_dir().join(format!("hm-path-{}", std::process::id()));
        let (one, two) = (tmp.join("one"), tmp.join("two"));
        std::fs::create_dir_all(one.join("adir")).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        for (file, mode) in [
            (two.join("tool"), 0o755),
            (one.join("early"), 0o755),
            (one.join("notes"), 0o644),
        ] {
            std::fs::write(&file, "").unwrap();
            std::fs::set_permissions(&file, PermissionsExt::from_mode(mode)).unwrap();
        }
        let path = std::env::join_paths([&one, Path::new("/nonexistent"), &two]).unwrap();
        // In the order asked for, whichever directory each is in.
        let names = ["tool", "absent", "notes", "adir", "early"];
        assert_eq!(installed(&names, &path), ["tool", "early"]);
        assert!(installed(&names, OsStr::new("")).is_empty());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn missing_dir_is_empty() {
        assert_eq!(listing(Path::new("/nonexistent/for/sure")), "");
    }
}
