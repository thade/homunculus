//! The context bundle: what every request sends alongside the request.
//! Minimal for now: cwd, a truncated listing, a one-line host description.
//! git, disk, the tool probe, host.md and practices.md come with milestone 4.

use std::path::Path;

use crate::model::Context;

/// Entries shown from the current directory before "…".
const LS_LIMIT: usize = 60;

pub fn build() -> anyhow::Result<Context> {
    let cwd = std::env::current_dir()?;
    Ok(Context {
        host: host(),
        ls: listing(&cwd),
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

/// Names only, sorted, directories marked with `/`, dotfiles included,
/// cut at `LS_LIMIT`. Unreadable directory → empty string.
fn listing(dir: &Path) -> String {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return String::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| {
            let mut name = e.file_name().to_string_lossy().into_owned();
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
    fn missing_dir_is_empty() {
        assert_eq!(listing(Path::new("/nonexistent/for/sure")), "");
    }
}
