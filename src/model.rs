//! Core types shared by the CLI, the provider, the parser and the session store.
//! See docs/data_model.md.

use std::ops::Range;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What the user asked for
#[derive(Debug, Clone)]
pub struct Request {
    pub text: String,
    pub follow_up: bool,
    pub read_only: bool,
}

/// Everything sent to the model alongside the request
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub host: String,
    pub practices: String,
    pub session: Vec<Step>,
    pub cwd: PathBuf,
    pub ls: String,
    pub git: Option<String>,
    pub disk: Option<String>,
    pub tools: Vec<String>,
    /// Aliases and functions of the user's that the request has the name of.
    pub own: Vec<String>,
}

/// What the model sends back
#[derive(Debug, Clone, Deserialize)]
pub struct Proposal {
    pub command: String,
    pub explanation: String,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub placeholders: Vec<String>,
}

impl Proposal {
    /// The gaps as they stand in the command, `<file>`, whichever way the
    /// model named them. Not a name with something in it that the shell or a
    /// regex would make more of.
    pub fn gaps(&self) -> impl Iterator<Item = String> {
        let plain = |c: char| c.is_alphanumeric() || " _-./@:".contains(c);
        let names = self.placeholders.iter();
        names
            .map(|name| name.trim_matches(['<', '>']))
            .filter(move |name| name.chars().all(plain))
            .map(|name| format!("<{name}>"))
    }

    /// Where the first gap is, counted in characters as shells do.
    pub fn first_gap(&self) -> Option<Range<usize>> {
        let cmd = &self.command;
        let (at, gap) = self.gaps().filter_map(|g| Some((cmd.find(&g)?, g))).min()?;
        let from = cmd[..at].chars().count();
        Some(from..from + gap.chars().count())
    }
}

/// Risk tier, decided by the parser. Variants are in increasing order of risk,
/// so `a.max(b)` is the riskier of the two and tier can only round up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tier {
    Read,
    WriteLocal,
    WriteWide,
    Privileged,
}

/// Menu decision
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Run,
    Prompt,
    Quit,
}

/// One line in `sessions/<id>.jsonl`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub id: String,
    pub request: String,
    /// What the model proposed.
    pub command: String,
    /// What actually ran, or None
    pub executed: Option<String>,
    pub cwd: PathBuf,
    pub tier: Tier,
    pub action: Action,
    pub exit_code: Option<i32>,
    pub at: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example step in docs/data_model.md, verbatim.
    const EXAMPLE: &str = r#"{
  "id": "k3f9",
  "request": "find all videos in this folder",
  "command": "find . -type f \\( -iname '*.mkv' ... \\)",
  "executed": "find . -type f \\( -iname '*.mkv' ... \\)",
  "cwd": "/home/me/videos",
  "tier": "read",
  "action": "run",
  "exit_code": 0,
  "at": "2026-10-23T14:02:11Z"
}"#;

    #[test]
    fn step_round_trips_through_the_documented_shape() {
        let step: Step = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(step.tier, Tier::Read);
        assert_eq!(step.action, Action::Run);
        assert_eq!(step.cwd, PathBuf::from("/home/me/videos"));
        let back: serde_json::Value = serde_json::to_value(&step).unwrap();
        let expected: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(back, expected);
    }

    #[test]
    fn documented_example_matches_the_doc_file() {
        let doc =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/data_model.md"))
                .unwrap();
        let normalise = |s: &str| s.split_whitespace().collect::<String>();
        assert!(
            doc.contains("```json\n{\n  \"id\": \"k3f9\""),
            "example block moved?"
        );
        let start = doc.find("{\n  \"id\": \"k3f9\"").unwrap();
        let end = doc[start..].find("\n}").unwrap() + start + 2;
        assert_eq!(normalise(&doc[start..end]), normalise(EXAMPLE));
    }

    #[test]
    fn tiers_order_by_risk_and_only_round_up() {
        assert!(Tier::Read < Tier::WriteLocal);
        assert!(Tier::WriteLocal < Tier::WriteWide);
        assert!(Tier::WriteWide < Tier::Privileged);
        assert_eq!(Tier::Read.max(Tier::WriteWide), Tier::WriteWide);
        assert_eq!(
            serde_json::to_string(&Tier::WriteLocal).unwrap(),
            "\"write-local\""
        );
    }

    #[test]
    fn the_first_gap_is_the_first_on_the_line() {
        let at = |command: &str, gaps: &[&str]| {
            let p = Proposal {
                command: command.into(),
                explanation: String::new(),
                warnings: vec![],
                placeholders: gaps.iter().map(|g| (*g).into()).collect(),
            };
            p.first_gap().map(|r| (r.start, r.end))
        };
        assert_eq!(at("scp <file> <host>:", &["host", "file"]), Some((4, 10)));
        assert_eq!(at("kill <pid>", &["<pid>"]), Some((5, 10)));
        assert_eq!(at("echo é😀 '<a b>'", &["a b"]), Some((9, 14)));
        assert_eq!(at("ssh <user@host>", &["user@host"]), Some((4, 15)));
        assert_eq!(at("sort <in", &["in"]), None);
        assert_eq!(at("sort <a|b>", &["a|b"]), None);
        assert_eq!(at("ls", &[]), None);
    }
}
