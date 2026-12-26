//! Core types shared by the CLI, the provider, the parser and the session store.
//! See docs/data_model.md.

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
}
