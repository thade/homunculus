use clap::{ArgGroup, CommandFactory, Parser, ValueEnum, error::ErrorKind};

use homunculus::model::Request;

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

fn main() -> anyhow::Result<()> {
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
        println!("fix; not yet");
    } else if let Some(shell) = cli.init {
        println!("init: {shell:?}");
    } else if cli.refresh {
        println!("refresh; not yet");
    } else if cli.request.is_empty() {
        Cli::command().print_help()?;
    } else {
        let req = Request {
            text: cli.request.join(" "),
            follow_up: cli.follow_up,
            read_only: cli.ro,
        };
        println!("{req:?}");
    }
    Ok(())
}
