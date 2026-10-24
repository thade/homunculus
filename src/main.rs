use clap::{CommandFactory, Parser, Subcommand, ValueEnum};

use homunculus::model::Request;

#[derive(Parser)]
#[command(name = "hm", version, about = "LLM-powered shell command assistant.")]
#[command(args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    request: Vec<String>,

    #[arg(short = 'n', long, global = true)]
    print_only: bool,

    #[arg(long, global = true)]
    ro: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Follow up from the previous command
    C {
        #[arg(required = true)]
        request: Vec<String>,
    },
    /// Retry the last failed command
    Fix,
    /// Print the hell hook, or regen host.md
    Init {
        shell: Option<Shell>,
        #[arg(long)]
        refresh: bool,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Shell {
    Zsh,
    Bash,
    Fish,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Command::C { request }) => {
            let req = Request {
                text: request.join(" "),
                follow_up: true,
                read_only: cli.ro,
            };
            println!("{req:?}");
        }
        Some(Command::Fix) => println!("fix; not yet"),
        Some(Command::Init { shell, refresh }) => println!("init: {shell:?} refresh={refresh}"),
        None if cli.request.is_empty() => Cli::command().print_help()?,
        None => {
            let req = Request {
                text: cli.request.join(" "),
                follow_up: false,
                read_only: cli.ro,
            };
            println!("{req:?}");
        }
    }
    Ok(())
}
