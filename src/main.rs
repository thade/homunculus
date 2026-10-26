use std::process::ExitCode;

use clap::{ArgGroup, CommandFactory, Parser, ValueEnum, error::ErrorKind};

use homunculus::model::Request;
use homunculus::provider::{Event, Host};
use homunculus::{config, context, provider};

#[derive(Parser)]
#[command(name = "hm", version, about = "LLM-powered shell command assistant.")]
#[command(group(ArgGroup::new("mode").args(["follow_up", "fix", "init", "refresh"])))]
struct Cli {
    // Everything from the first word on is the request, so `grep -n` stays in it
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    request: Vec<String>,

    /// Follow up from the previous command
    #[arg(short = 'c', long = "continue", requires = "request")]
    follow_up: bool,

    /// Retry the last failed command
    #[arg(long, conflicts_with = "request")]
    fix: bool,

    /// Print the shell hook
    #[arg(long, value_name = "SHELL", conflicts_with = "request")]
    init: Option<Shell>,

    /// Regenerate host.md
    #[arg(long, conflicts_with = "request")]
    refresh: bool,

    /// Print the command only, no menu (for scripts and non-tty use)
    #[arg(short = 'n', long)]
    print_only: bool,

    /// Only propose read-only commands
    #[arg(long)]
    ro: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Shell {
    Zsh,
    Bash,
    Fish,
}

/// What the binary gives the provider. Lookups are not enabled yet; retries
/// are shown on stderr so the user knows why nothing is happening.
struct CliHost;

impl Host for CliHost {
    fn lookup(&mut self, _command: &str) -> Result<String, String> {
        Err("lookups are not enabled yet".into())
    }

    fn notify(&mut self, event: Event) {
        match event {
            Event::Retrying {
                status,
                attempt,
                delay,
            } => {
                eprintln!(
                    "hm: API returned {status}; retry {attempt} in {}s",
                    delay.as_secs()
                );
            }
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hm: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();

    // allow_hyphen_values would otherwise turn a mistyped flag into a request
    if let Some(first) = cli.request.first().filter(|w| w.starts_with('-')) {
        Cli::command()
            .error(
                ErrorKind::UnknownArgument,
                format!("unexpected argument '{first}'"),
            )
            .exit();
    }

    if cli.fix {
        anyhow::bail!("--fix is not implemented yet");
    }
    if let Some(shell) = cli.init {
        anyhow::bail!("--init {shell:?} is not implemented yet");
    }
    if cli.refresh {
        anyhow::bail!("--refresh is not implemented yet");
    }
    if cli.request.is_empty() {
        Cli::command().print_help()?;
        return Ok(());
    }

    let req = Request {
        text: cli.request.join(" "),
        follow_up: cli.follow_up,
        read_only: cli.ro,
    };
    let cfg = config::load()?;
    let ctx = context::build()?;
    let provider = provider::from_config(&cfg.provider)?;
    let proposal = provider.propose(&req, &ctx, &mut CliHost)?;

    // No parser, tiers or menu yet: print the command, and unless -n, say what it does.
    println!("{}", proposal.command);
    if !cli.print_only {
        eprintln!("  {}", proposal.explanation);
        for w in &proposal.warnings {
            eprintln!("  ⚠ {w}");
        }
        if !proposal.placeholders.is_empty() {
            eprintln!("  fill in: {}", proposal.placeholders.join(", "));
        }
    }
    Ok(())
}
