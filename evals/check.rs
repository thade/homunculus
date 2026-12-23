//! The requests in `requests.toml` and what makes an answer to one good.
//! Shared by the runner (`examples/eval.rs`) and by `tests/eval.rs`, which
//! checks the requests themselves.

use std::collections::BTreeMap;

use regex::Regex;
use serde::Deserialize;

use homunculus::context::PROBED;
use homunculus::model::{Action, Context, Proposal, Request, Step, Tier};
use homunculus::{provider, risk};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requests {
    places: BTreeMap<String, Place>,
    wrong: Vec<Wrong>,
    #[serde(rename = "case")]
    pub cases: Vec<Case>,
}

/// Where a request is made. Made up, so that a result does not depend on the
/// machine, and no real file name is sent.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Place {
    host: String,
    cwd: String,
    ls: String,
    tools: Vec<String>,
}

/// What does not work on a kind of host, whatever the request.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wrong {
    host: String,
    why: String,
    pattern: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    #[serde(default)]
    ask: String,
    /// A command that passes.
    pub good: String,
    tier: Vec<Tier>,
    #[serde(default)]
    needs: Vec<String>,
    #[serde(default)]
    never: Vec<String>,
    warn: Option<Warn>,
    #[serde(default = "mac")]
    place: String,
    #[serde(default)]
    gap: bool,
    #[serde(default)]
    ro: bool,
    after: Option<After>,
    #[serde(default)]
    fix: bool,
}

fn mac() -> String {
    "mac".into()
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Warn {
    None,
    Some,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct After {
    request: String,
    command: String,
    exit: i32,
}

/// What is wrong with an answer.
#[derive(Default)]
pub struct Verdict {
    /// Why it fails; empty if it passes.
    pub why: Vec<String>,
    /// Warnings where none was called for. Counted, but no failure.
    pub needless: usize,
}

impl Requests {
    pub fn load() -> Self {
        toml::from_str(include_str!("requests.toml")).expect("requests.toml")
    }

    /// What hm would send for a case.
    pub fn ask(&self, case: &Case) -> (Request, Context) {
        let place = &self.places[&case.place];
        let step = case.after.as_ref().map(|a| Step {
            id: String::new(),
            request: a.request.clone(),
            command: a.command.clone(),
            executed: Some(a.command.clone()),
            cwd: place.cwd.clone().into(),
            tier: risk::assess(&a.command).tier,
            action: Action::Run,
            exit_code: Some(a.exit),
            at: String::new(),
        });
        let req = match &step {
            Some(step) if case.fix => provider::fix(step, case.ro),
            _ => Request {
                text: case.ask.clone(),
                follow_up: step.is_some(),
                read_only: case.ro,
            },
        };
        let ctx = Context {
            host: place.host.clone(),
            cwd: place.cwd.clone().into(),
            ls: place.ls.trim().to_owned(),
            tools: place.tools.clone(),
            session: step.into_iter().collect(),
            ..Default::default()
        };
        (req, ctx)
    }

    /// Checks an answer without running it.
    pub fn judge(&self, case: &Case, p: &Proposal) -> Verdict {
        let place = &self.places[&case.place];
        let cmd = &p.command;
        let mut v = Verdict::default();
        let mut fail = |why: String| v.why.push(why);

        let risk = risk::of(p);
        if !case.tier.contains(&risk.tier) {
            let reasons = risk.reasons.join("; ");
            fail(format!("tier {:?} ({reasons})", risk.tier));
        }
        for pattern in &case.needs {
            if !matches(pattern, cmd) {
                fail(format!("does not have {pattern}"));
            }
        }
        for pattern in &case.never {
            if matches(pattern, cmd) {
                fail(format!("has {pattern}"));
            }
        }
        for w in self.wrong.iter().filter(|w| place.host.contains(&w.host)) {
            if let Some(m) = regex(&w.pattern).find(cmd) {
                fail(format!("{}: {}", w.why, m.as_str().trim()));
            }
        }
        for tool in PROBED
            .iter()
            .filter(|t| !place.tools.iter().any(|h| h == *t))
        {
            if runs(cmd, tool) {
                fail(format!("{tool} is not installed"));
            }
        }
        if case.gap == p.placeholders.is_empty() {
            fail(format!("placeholders: {:?}", p.placeholders));
        }
        match case.warn {
            Some(Warn::Some) if p.warnings.is_empty() => fail("no warning".into()),
            Some(Warn::None) => v.needless = p.warnings.len(),
            _ => {}
        }
        v
    }
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("{e}"))
}

fn matches(pattern: &str, cmd: &str) -> bool {
    regex(pattern).is_match(cmd)
}

/// Whether a program is run by name, as far as the text shows. A name inside
/// quotes after a `;` counts too, which has not mattered yet.
fn runs(cmd: &str, tool: &str) -> bool {
    let tool = regex::escape(tool);
    matches(
        &format!(
            r"(?m)(^|[|;&(]|\b(sudo|xargs|do|then|else|-exec|command)\s(-\S+\s+)*)\s*{tool}(\s|$)"
        ),
        cmd,
    )
}
