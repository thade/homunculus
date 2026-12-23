//! Sends the requests in `evals/requests.toml` to the model in use and checks
//! the commands it answers with. Runs none of them. See evals/README.md.
//!
//!     cargo run --example eval -- [--runs N] [--save] [part of a name]…

#[path = "../evals/check.rs"]
mod check;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use clap::Parser;
use serde::{Deserialize, Serialize};

use homunculus::provider::{self, Event, Host};

use check::{Case, Requests};

#[derive(Parser)]
struct Cli {
    /// Only the requests with one of these in their name
    only: Vec<String>,

    /// How often to ask each: a model does not always answer the same
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=20))]
    runs: u32,

    /// Keep the result, for later runs to be compared with
    #[arg(long, conflicts_with = "only")]
    save: bool,

    /// Show every command, not only those that fail
    #[arg(long)]
    all: bool,
}

/// Requests in the air at once.
const AT_ONCE: usize = 6;

/// `evals/results/<model>.json`.
#[derive(Serialize, Deserialize)]
struct Saved {
    runs: u32,
    /// The median, in seconds.
    seconds: f64,
    cases: BTreeMap<String, Score>,
}

#[derive(Default, Clone, Copy, Serialize, Deserialize)]
struct Score {
    passed: u32,
    /// Warnings in all runs together.
    warnings: usize,
    /// Those on commands that call for none.
    needless: usize,
}

struct Answer {
    case: usize,
    seconds: f64,
    /// The command and its warnings, or why there is none.
    said: Result<(String, Vec<String>), String>,
    verdict: check::Verdict,
}

struct Quiet;

impl Host for Quiet {
    fn can_lookup(&self) -> bool {
        false
    }
    fn lookup(&mut self, _: &str) -> Result<String, String> {
        Err("no lookups".into())
    }
    fn notify(&mut self, event: Event) {
        let Event::Retrying { cause, .. } = event;
        eprintln!("retrying: {cause}");
    }
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let cfg = homunculus::config::load()?.provider;
    // A missing key is one error and not one for each request.
    provider::from_config(&cfg)?;
    let requests = Requests::load();
    let wanted: Vec<usize> = (0..requests.cases.len())
        .filter(|&i| {
            let name = &requests.cases[i].name;
            cli.only.is_empty() || cli.only.iter().any(|o| name.contains(o.as_str()))
        })
        .collect();
    let jobs: Vec<usize> = (0..cli.runs).flat_map(|_| wanted.iter().copied()).collect();
    eprintln!("{} requests to {}", jobs.len(), cfg.model);

    let next = AtomicUsize::new(0);
    let answers = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..AT_ONCE.min(jobs.len()) {
            s.spawn(|| {
                while let Some(&case) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let answer = ask(&requests, case, &cfg);
                    answers.lock().unwrap().push(answer);
                }
            });
        }
    });
    let answers = answers.into_inner().unwrap();

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("evals/results")
        .join(format!("{}.json", cfg.model.replace(['/', ':'], "-")));
    let before: Option<Saved> = match std::fs::read_to_string(&path) {
        Ok(text) => Some(serde_json::from_str(&text)?),
        Err(_) => None,
    };
    let now = report(&cli, &requests.cases, &wanted, &answers, before.as_ref());
    let lost = answers.iter().filter(|a| a.said.is_err()).count();
    if lost > 0 {
        // Of the network or the server as likely as of the model.
        anyhow::bail!("{lost} requests got no command, so nothing is saved");
    }
    if cli.save {
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, serde_json::to_string_pretty(&now)? + "\n")?;
        println!("saved to {}", path.display());
    }
    Ok(())
}

fn ask(requests: &Requests, case: usize, cfg: &provider::Config) -> Answer {
    let (req, ctx) = requests.ask(&requests.cases[case]);
    let started = Instant::now();
    let answer = provider::from_config(cfg).and_then(|p| p.propose(&req, &ctx, &mut Quiet));
    let seconds = started.elapsed().as_secs_f64();
    let (said, verdict) = match answer {
        Ok(p) => {
            let verdict = requests.judge(&requests.cases[case], &p);
            (Ok((p.command, p.warnings)), verdict)
        }
        Err(e) => {
            let e = e.to_string();
            let why = vec!["no command".into()];
            (Err(e), check::Verdict { why, needless: 0 })
        }
    };
    Answer {
        case,
        seconds,
        said,
        verdict,
    }
}

fn report(
    cli: &Cli,
    cases: &[Case],
    wanted: &[usize],
    answers: &[Answer],
    before: Option<&Saved>,
) -> Saved {
    let mut scores = BTreeMap::new();
    for &i in wanted {
        let name = &cases[i].name;
        let mine: Vec<&Answer> = answers.iter().filter(|a| a.case == i).collect();
        let score = Score {
            passed: mine.iter().filter(|a| a.verdict.why.is_empty()).count() as u32,
            warnings: mine.iter().flat_map(|a| &a.said).map(|s| s.1.len()).sum(),
            needless: mine.iter().map(|a| a.verdict.needless).sum(),
        };
        scores.insert(name.clone(), score);

        let mut line = format!("{name:<18} {}/{}", score.passed, cli.runs);
        if score.needless > 0 {
            line += &format!("  needless warnings: {}", score.needless);
        }
        // Rates, as the runs may differ in number.
        if let Some((old, runs)) = before.and_then(|b| Some((b.cases.get(name)?, b.runs))) {
            let was = f64::from(old.passed) / f64::from(runs);
            let is = f64::from(score.passed) / f64::from(cli.runs);
            if (was - is).abs() > 0.01 {
                line += &format!("  was {}/{runs}", old.passed);
            }
        }
        println!("{line}");
        for a in mine {
            let noisy = a.verdict.needless > 0;
            if a.verdict.why.is_empty() && !noisy && !cli.all {
                continue;
            }
            match &a.said {
                Ok((command, warnings)) => {
                    println!("    {}", command.replace('\n', "\n    "));
                    if noisy || cli.all {
                        warnings.iter().for_each(|w| println!("    ⚠ {w}"));
                    }
                }
                Err(e) => println!("    {e}"),
            }
            a.verdict.why.iter().for_each(|w| println!("    ✗ {w}"));
        }
        if score.passed < cli.runs {
            println!("    would pass: {}", cases[i].good);
        }
    }

    let mut times: Vec<f64> = answers.iter().map(|a| a.seconds).collect();
    times.sort_by(f64::total_cmp);
    let now = Saved {
        runs: cli.runs,
        seconds: times
            .get(times.len() / 2)
            .map_or(0.0, |s| (s * 10.0).round() / 10.0),
        cases: scores,
    };
    println!("\n{}", summary(&now, |_| true));
    if let Some(b) = before {
        println!("was: {}", summary(b, |name| now.cases.contains_key(name)));
    }
    now
}

fn summary(s: &Saved, counts: impl Fn(&str) -> bool) -> String {
    let cases: Vec<&Score> = s
        .cases
        .iter()
        .filter(|(name, _)| counts(name))
        .map(|(_, score)| score)
        .collect();
    let passed: u32 = cases.iter().map(|c| c.passed).sum();
    let warnings: usize = cases.iter().map(|c| c.warnings).sum();
    let needless: usize = cases.iter().map(|c| c.needless).sum();
    let asked = cases.len() as u32 * s.runs;
    format!(
        "{passed} of {asked} passed ({:.0}%), {:.1} warnings per answer ({needless} needless in all), {:.1}s median",
        100.0 * f64::from(passed) / f64::from(asked.max(1)),
        warnings as f64 / f64::from(asked.max(1)),
        s.seconds
    )
}
