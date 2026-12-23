use std::io::IsTerminal;
use std::process::ExitCode;

use clap::{ArgGroup, CommandFactory, Parser, ValueEnum, error::ErrorKind};

use homunculus::config::Confirm;
use homunculus::hook::{self, Action, Hook};
use homunculus::model::{Context, Proposal, Request, Tier};
use homunculus::provider::{Event, Host, Provider};
use homunculus::redact::{self, redact};
use homunculus::risk::{self, Risk};
use homunculus::ui::{
    Outcome, Style, Terminal, Thinking, Tty, badge, body, menu, pasteable, prose, say,
};
use homunculus::{config, context, provider, run};

#[derive(Parser)]
#[command(name = "hm", version, about = "LLM-powered shell command assistant.")]
#[command(group(ArgGroup::new("mode").args(["follow_up", "fix", "init", "refresh", "config"])))]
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

    /// Print the settings in use, without the API key
    #[arg(long, conflicts_with = "request")]
    config: bool,

    /// Print the command only, no menu (for scripts and non-tty use)
    #[arg(short = 'n', long)]
    print_only: bool,

    /// Only propose read-only commands
    #[arg(long)]
    ro: bool,

    /// Print how long it took from launch until the menu (or the command) appeared
    #[arg(long)]
    time_to_input: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Shell {
    Zsh,
    Bash,
}

/// What the binary gives the provider. Lookups are not built yet
/// (docs/design.md § Safe lookups), so none are offered; retries are shown on stderr so the user knows why nothing is happening.
struct CliHost<'t> {
    /// On the screen while the model is asked, if there is one.
    thinking: Option<Thinking<'t>>,
}

impl Host for CliHost<'_> {
    fn can_lookup(&self) -> bool {
        false
    }

    fn lookup(&mut self, _command: &str) -> Result<String, String> {
        Err("lookups are not enabled yet".into())
    }

    fn notify(&mut self, event: Event) {
        match event {
            Event::Retrying {
                cause,
                attempt,
                delay,
            } => {
                if let Some(line) = &mut self.thinking {
                    line.hide();
                }
                eprintln!("hm: {cause}; retry {attempt} in {}s", delay.as_secs());
                if let Some(line) = &mut self.thinking {
                    line.show();
                }
            }
        }
    }
}

/// Said after a command was printed with something escaped: what is on
/// screen is not the command, so it must not be pasted as if it were.
const NOT_EXACT: &str = "hidden characters are shown as escapes: the printed command is not exact";

/// Shown with a command such as `cd` when no shell hook will carry it out.
const NO_HOOK: &str = "this only affects the shell it runs in, which ends with it; \
     to run it in yours, add eval \"$(hm --init zsh)\" to ~/.zshrc";

/// Said when the request had a secret in it.
const LEFT_OUT: &str = "what looks like a secret was not sent; if the command needs it, \
     you fill it in at the prompt";

/// Said when a command starts: it may take long to print anything.
const RUNNING: &str = "running… (Ctrl-C stops it)";

/// The command on stdout. A pipe gets the exact bytes. A person at a
/// terminal gets it escaped like the menu shows it, except that line breaks
/// and tabs stay literal so a multi-line command still pastes. Says whether
/// anything was escaped, so the caller can add the note.
fn print_command(cmd: &str) -> bool {
    if std::io::stdout().is_terminal() {
        let (shown, escaped) = pasteable(cmd);
        println!("{shown}");
        escaped
    } else {
        println!("{cmd}");
        false
    }
}

/// Asks the model. Under `--ro` a command that may write goes back once with
/// the reasons.
fn propose(
    provider: &dyn Provider,
    req: &Request,
    ctx: &Context,
    tty: Option<&mut Tty>,
) -> anyhow::Result<Proposal> {
    if redact(&req.text) != req.text {
        eprintln!("hm: {LEFT_OUT}");
    }
    let mut host = CliHost {
        thinking: tty.map(|t| Thinking::new(t)),
    };
    let proposal = with_gaps(provider.propose(req, ctx, &mut host)?);
    let risk = risk::of(&proposal);
    if !req.read_only || risk.tier == Tier::Read {
        return Ok(proposal);
    }
    let change = format!(
        "it must only read, and it was not recognised as read-only: {}. \
         Use only plain read-only commands.",
        risk.reasons.join("; ")
    );
    let again = provider::refine(req, &proposal.command, &change);
    Ok(with_gaps(provider.propose(&again, ctx, &mut host)?))
}

/// A secret that was kept from the model is a gap in its command, for the
/// user to fill in like any other: it cannot run as it is.
fn with_gaps(mut p: Proposal) -> Proposal {
    if p.command.contains(redact::MARK) && !p.placeholders.iter().any(|g| g == redact::MARK) {
        p.placeholders.push(redact::MARK.into());
    }
    p
}

/// The cap of `--ro`, on whatever is about to be shown or printed.
fn capped(req: &Request, p: &Proposal) -> anyhow::Result<Risk> {
    let risk = risk::of(p);
    if req.read_only && risk.tier != Tier::Read {
        let why = prose(&risk.reasons.join("; "));
        let (cmd, _) = pasteable(&p.command);
        anyhow::bail!("--ro: the command may do more than read ({why}):\n{cmd}");
    }
    Ok(risk)
}

fn main() -> ExitCode {
    match main_inner() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("hm: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn main_inner() -> anyhow::Result<ExitCode> {
    let started = std::time::Instant::now();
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
    match cli.init {
        Some(Shell::Zsh) => {
            print!("{}", hook::ZSH);
            return Ok(ExitCode::SUCCESS);
        }
        Some(Shell::Bash) => anyhow::bail!("--init bash is not implemented yet"),
        None => {}
    }
    if cli.refresh {
        anyhow::bail!("--refresh is not implemented yet");
    }
    if cli.config {
        print!("{}", config::show(&config::load()?)?);
        return Ok(ExitCode::SUCCESS);
    }
    if cli.request.is_empty() {
        Cli::command().print_help()?;
        return Ok(ExitCode::SUCCESS);
    }

    let req = Request {
        text: cli.request.join(" "),
        follow_up: cli.follow_up,
        read_only: cli.ro,
    };
    let cfg = config::load()?;
    let ctx = context::build()?;
    // -n, or no terminal: print the command and stop.
    let mut tty = if cli.print_only { None } else { Tty::open() };
    // Test hook: HM_FAKE_PROPOSAL holds a Proposal as JSON, so the menu can be
    // driven on a pty (tests/pty.sh) without a model or a key.
    let (provider, mut proposal) = match std::env::var("HM_FAKE_PROPOSAL") {
        Ok(json) => {
            drop(tty.as_mut().map(|t| Thinking::new(t)));
            (None, with_gaps(serde_json::from_str(&json)?))
        }
        Err(_) => {
            let p = provider::from_config(&cfg.provider)?;
            let proposal = propose(&*p, &req, &ctx, tty.as_mut())?;
            (Some(p), proposal)
        }
    };

    let mut risk = capped(&req, &proposal)?;

    if cli.time_to_input {
        eprintln!("hm: {:.2}s to input", started.elapsed().as_secs_f64());
    }
    let Some(mut tty) = tty else {
        if print_command(&proposal.command) {
            eprintln!("hm: {NOT_EXACT}");
        }
        // No terminal to show the menu on, but a person may be reading stderr:
        // the warnings and the gaps go there, folded and escaped as the menu
        // would show them.
        if !cli.print_only {
            if risk.tier != Tier::Read {
                eprintln!("  {}", badge(&risk, None));
            }
            for w in &proposal.warnings {
                eprintln!("  ⚠ {}", prose(w));
            }
            if !proposal.placeholders.is_empty() {
                eprintln!("  fill in: {}", prose(&proposal.placeholders.join(", ")));
            }
        }
        return Ok(ExitCode::SUCCESS);
    };

    let st = Style::new(tty.colour());
    let hook = Hook::from_env();
    loop {
        if hook.is_none() && hook::changes_shell(&proposal.command) {
            proposal.warnings.push(NO_HOOK.into());
        }
        let outcome = if cfg.confirm == Confirm::Prompt {
            // No keys to press, but the proposal is shown the same way.
            tty.write(&body(&proposal, &risk, st, tty.width(), tty.height()))?;
            Outcome::Prompt(proposal.command.clone())
        } else {
            menu(&mut tty, &proposal, &risk)?
        };

        match outcome {
            Outcome::Run(cmd) => {
                if let Some(hook) = hook {
                    let action = Action::to_run(&cmd);
                    hook.send(action, &cmd)?;
                    // The others show up at the prompt at once.
                    if action == Action::Run {
                        say(&mut tty, st, RUNNING)?;
                    }
                    return Ok(ExitCode::SUCCESS);
                }
                say(&mut tty, st, RUNNING)?;
                let code = run::run(&cmd)?;
                return Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)));
            }
            Outcome::Prompt(cmd) if hook.is_some() => {
                if let Some(hook) = hook {
                    hook.send(Action::Prompt, &cmd)?;
                }
                return Ok(ExitCode::SUCCESS);
            }
            Outcome::Prompt(cmd) | Outcome::Copy(cmd) => {
                match run::copy(&cmd) {
                    Ok(tool) => {
                        let said = format!("copied to the clipboard with {tool}; paste to run");
                        say(&mut tty, st, &said)?;
                    }
                    Err(e) => {
                        if print_command(&cmd) {
                            say(&mut tty, st, NOT_EXACT)?;
                        }
                        say(&mut tty, st, &e.to_string())?;
                    }
                }
                return Ok(ExitCode::SUCCESS);
            }
            Outcome::Refine(change) => {
                let Some(provider) = &provider else {
                    anyhow::bail!("refine needs a model; unset HM_FAKE_PROPOSAL");
                };
                let again = provider::refine(&req, &proposal.command, &change);
                proposal = propose(&**provider, &again, &ctx, Some(&mut tty))?;
                risk = capped(&req, &proposal)?;
            }
            Outcome::Quit => return Ok(ExitCode::SUCCESS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("hm").chain(args.iter().copied()))
    }

    #[test]
    fn request_words_that_look_like_modes_are_still_a_request() {
        let cli = parse(&["fix", "the", "wifi"]).unwrap();
        assert_eq!(cli.request, ["fix", "the", "wifi"]);
        assert!(!cli.fix);
    }

    #[test]
    fn hyphens_inside_the_request_are_kept() {
        let cli = parse(&["show", "matches", "with", "grep", "-n"]).unwrap();
        assert_eq!(cli.request.last().unwrap(), "-n");
        assert!(!cli.print_only);
        let cli = parse(&["find", "x", "--ro"]).unwrap();
        assert!(!cli.ro);
    }

    #[test]
    fn flags_before_the_request_apply() {
        let cli = parse(&["-n", "--ro", "-c", "list", "them"]).unwrap();
        assert!(cli.print_only && cli.ro && cli.follow_up);
        assert_eq!(cli.request, ["list", "them"]);
        assert!(parse(&["--time-to-input", "x"]).unwrap().time_to_input);
        assert!(!cli.time_to_input);
    }

    #[test]
    fn modes_are_mutually_exclusive_and_need_or_refuse_a_request() {
        assert!(parse(&["--fix", "--init", "zsh"]).is_err());
        assert!(parse(&["-c"]).is_err());
        assert!(parse(&["--fix", "x"]).is_err());
        assert!(parse(&["--refresh"]).unwrap().refresh);
        assert!(parse(&["--config"]).unwrap().config);
        assert!(parse(&["--config", "x"]).is_err());
    }
}
