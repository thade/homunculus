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
