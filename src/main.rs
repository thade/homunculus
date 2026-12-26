use std::io::{self, IsTerminal, Write};
use std::ops::Range;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use clap::{ArgGroup, CommandFactory, Parser, ValueEnum, error::ErrorKind};

use homunculus::config::{Config, Confirm};
use homunculus::hook::{self, Action, Hook, Route};
use homunculus::model::{self, Context, Proposal, Request, Step, Tier};
use homunculus::names::Names;
use homunculus::provider::{Event, Host, Provider};
use homunculus::redact::{self, redact};
use homunculus::risk::Risk;
use homunculus::risk::programs;
use homunculus::session::{self, Session};
use homunculus::ui::{
    Outcome, Remedy, Style, Terminal, Thinking, Tty, badge, menu, nudge, pasteable, prompt, prose,
    remedy, say,
};
use homunculus::{config, context, failure, installed, provider, run};

#[derive(Parser)]
#[command(
    name = "hm",
    version,
    about = "Turns a plain-English request into a shell command, and runs it when you say so"
)]
#[command(group(ArgGroup::new("mode").args(["follow_up", "fix", "init", "config", "exit", "nudge"])))]
struct Cli {
    /// What you want, in your own words; options go before it
    // Everything from the first word on is the request, so `grep -n` stays in it
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    request: Vec<String>,

    /// Follow up from the previous command
    #[arg(short = 'c', long = "continue", requires = "request")]
    follow_up: bool,

    /// Get another command for the last one, which failed
    #[arg(long, conflicts_with = "request")]
    fix: bool,

    /// Print the shell hook
    #[arg(long, value_name = "SHELL", conflicts_with = "request")]
    init: Option<Shell>,

    /// Print the settings in use, without the API key
    #[arg(long, conflicts_with = "request")]
    config: bool,

    /// How a command that the shell hook was given has ended
    #[arg(
        long,
        value_name = "CODE",
        hide = true,
        requires = "step",
        conflicts_with = "request"
    )]
    exit: Option<i32>,

    /// The step it was
    #[arg(long, value_name = "ID", hide = true, requires = "exit")]
    step: Option<String>,

    /// Have the terminal send the key that the bash hook waits for
    #[arg(long, hide = true, conflicts_with = "request")]
    nudge: bool,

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
                complain(&format!("{cause}; retry {attempt} in {}s", delay.as_secs()));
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
/// `shell` is the user's, as `$SHELL` has it.
fn no_hook(shell: &str, mac: bool) -> String {
    // The Mac's Terminal starts bash as a login shell, which does not read
    // ~/.bashrc.
    let how = match shell.rsplit('/').next() {
        Some("zsh") => "add eval \"$(hm --init zsh)\" to ~/.zshrc",
        Some("bash") if mac => "add eval \"$(hm --init bash)\" to ~/.bash_profile",
        Some("bash") => "add eval \"$(hm --init bash)\" to ~/.bashrc",
        _ => "use hm from zsh or bash, with the hook that hm --init prints",
    };
    format!("this only affects the shell it runs in, which ends with it; to run it in yours, {how}")
}

/// Said when the request had a secret in it.
const LEFT_OUT: &str = "what looks like a secret was not sent; if the command needs it, \
     you fill it in at the prompt";

/// Said when a command starts: it may take long to print anything.
const RUNNING: &str = "running… (Ctrl-C stops it)";

/// The command on stdout. A pipe gets the exact bytes. A person at a
/// terminal gets it escaped like the menu shows it, except that line breaks
/// and tabs stay literal so a multi-line command still pastes. Says whether
/// anything was escaped, so the caller can add the note.
fn print_command(cmd: &str) -> io::Result<bool> {
    let (shown, escaped) = if io::stdout().is_terminal() {
        pasteable(cmd)
    } else {
        (cmd.to_owned(), false)
    };
    print_out(&format!("{shown}\n"))?;
    Ok(escaped)
}

/// On stdout. That its reader has gone is no error: `hm --config | head -1`.
fn print_out(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        other => other,
    }
}

/// A line on stderr, if that can be written to: there is nowhere to say so
/// when it cannot, and `eprintln!` would panic.
fn say_err(line: &str) {
    let _ = writeln!(io::stderr(), "{line}");
}

/// Asks the model. A command goes back once, with what is wrong with it: it
/// needs a program that is not here, or under `--ro` it may write.
fn propose(
    provider: &dyn Provider,
    req: &Request,
    ctx: &Context,
    tty: Option<&mut Tty>,
    to: Route,
) -> anyhow::Result<Proposal> {
    if redact(&req.text) != req.text {
        say_err(&format!("hm: {LEFT_OUT}"));
    }
    let mut host = CliHost {
        thinking: tty.map(|t| Thinking::new(t)),
    };
    let proposal = with_gaps(provider.propose(req, ctx, &mut host)?);
    let risk = hook::rate(&proposal, to);
    let allowed = |risk: &Risk| !req.read_only || risk.tier == Tier::Read;
    let missing = installed::missing(&proposal, to);
    let mut change = vec![];
    if !allowed(&risk) {
        change.push(format!(
            "it must only read, and it was not recognised as read-only: {}. \
             Use only plain read-only commands.",
            risk.reasons.join("; ")
        ));
        if !proposal.placeholders.is_empty() {
            change.push("Put each <placeholder> in quotes, or it is a redirect.".into());
        }
    }
    if !missing.is_empty() {
        change.push(format!(
            "it needs {}, not found on this machine. Use what is installed.",
            installed::list(&missing)
        ));
        if !req.read_only {
            change.push(
                "Only if nothing installed can do it, propose the command that installs what \
                 is needed, and nothing after that."
                    .into(),
            );
        }
    }
    if change.is_empty() {
        return Ok(proposal);
    }
    let again = provider::refine(req, &proposal.command, &change.join(" "));
    let second = provider.propose(&again, ctx, &mut host).map(with_gaps);
    match second {
        Ok(mut p) if allowed(&hook::rate(&p, to)) => {
            let named: Vec<_> = missing
                .into_iter()
                .filter(|name| has_command(&req.text, name))
                .collect();
            if !named.is_empty() && !programs::installs(&p) {
                let what = installed::list(&named);
                let was = if named.len() == 1 { "was" } else { "were" };
                p.warnings.insert(
                    0,
                    format!("{what} {was} not found here, so this does without"),
                );
            }
            Ok(p)
        }
        // All that was wrong with the first is said beside it.
        _ if allowed(&risk) => Ok(proposal),
        other => Ok(other?),
    }
}

/// A secret that was kept from the model is a gap in its command, for the
/// user to fill in like any other: it cannot run as it is.
fn with_gaps(mut p: Proposal) -> Proposal {
    if p.command.contains(redact::MARK) && !p.placeholders.iter().any(|g| g == redact::MARK) {
        p.placeholders.push(redact::MARK.into());
    }
    p
}

/// The rating of whatever is about to be shown or printed. An error if it could
/// not run at all, or under `--ro` may do more than read.
fn capped(req: &Request, p: &Proposal, to: Route) -> anyhow::Result<Risk> {
    if let Some(why) = hook::cannot_run(&p.command) {
        anyhow::bail!(why);
    }
    let risk = hook::rate(p, to);
    if req.read_only && risk.tier != Tier::Read {
        let why = prose(&risk.reasons.join("; "));
        let (cmd, _) = pasteable(&p.command);
        anyhow::bail!("--ro: the command may do more than read ({why}):\n{cmd}");
    }
    Ok(risk)
}

/// An error on stderr. It may quote a server or the model, so it is escaped
/// like a command, and what looks like a secret is taken out.
fn complain(what: &str) {
    say_err(&format!("hm: {}", pasteable(&redact(what)).0));
}

fn main() -> ExitCode {
    match main_inner() {
        Ok(code) => code,
        Err(e) => {
            complain(&format!("{e:#}"));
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

    match cli.init {
        Some(Shell::Zsh) => {
            print_out(hook::ZSH)?;
            return Ok(ExitCode::SUCCESS);
        }
        Some(Shell::Bash) => {
            print_out(&hook::bash())?;
            return Ok(ExitCode::SUCCESS);
        }
        None => {}
    }
    if cli.nudge {
        nudge()?;
        return Ok(ExitCode::SUCCESS);
    }
    if cli.config {
        print_out(&config::show(&config::load()?)?)?;
        return Ok(ExitCode::SUCCESS);
    }
    if cli.request.is_empty() && !cli.fix && cli.exit.is_none() {
        return match Cli::command().print_help() {
            Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(e.into()),
            _ => Ok(ExitCode::SUCCESS),
        };
    }

    let mut hm = Hm::new(config::load()?, cli.print_only)?;
    hm.time_from = cli.time_to_input.then_some(started);

    if let (Some(code), Some(step)) = (cli.exit, &cli.step) {
        return hm.ended(step, code);
    }
    if cli.fix {
        return hm.fix(cli.ro);
    }
    let text = cli.request.join(" ");
    let req = Request {
        text: text.clone(),
        follow_up: cli.follow_up,
        read_only: cli.ro,
    };
    let after = if cli.follow_up {
        let last = hm.last()?;
        hm.about("after", &last.request)?;
        Some(last)
    } else {
        None
    };
    hm.ask(Ask {
        req,
        name: text,
        after,
    })
}

/// A request on its way to a command.
struct Ask {
    req: Request,
    /// What the user asked for, in their words: a step is known by it.
    name: String,
    /// The step it builds on. The model is told of the steps only then: any
    /// other request stands alone, and no more is sent than it takes.
    after: Option<Step>,
}

/// What came of a request.
enum End {
    /// Nothing more to do here.
    Done(ExitCode),
    /// It ran, without a hook, and this is the step and the exit code.
    Ran(Option<Step>, i32),
}

struct Hm {
    cfg: Config,
    /// `None` with `-n`, or when there is none to open.
    tty: Option<Tty>,
    st: Style,
    print_only: bool,
    hook: Option<Hook>,
    /// What the hook says that the user's shell has.
    names: Option<Rc<Names>>,
    cwd: PathBuf,
    /// `None` if this shell cannot be told from another.
    session: Option<Session>,
    time_from: Option<std::time::Instant>,
}

impl Hm {
    fn new(cfg: Config, print_only: bool) -> anyhow::Result<Self> {
        let tty = if print_only { None } else { Tty::open() };
        let hook = Hook::from_env();
        let hooked = hook.is_some();
        let session = session::id_from_env(hooked)
            .zip(config::dir().ok())
            .map(|(id, dir)| Session::load(&dir.join("sessions"), &id, cfg.session_steps));
        Ok(Self {
            st: Style::new(tty.as_ref().is_some_and(|t| t.colour())),
            cfg,
            tty,
            print_only,
            hook,
            names: Names::from_env().map(Rc::new),
            cwd: std::env::current_dir().unwrap_or_default(),
            session,
            time_from: None,
        })
    }

    /// The step to build on.
    fn last(&self) -> anyhow::Result<Step> {
        match &self.session {
            None => anyhow::bail!(
                "hm cannot tell what ran in this terminal; \
                 if the shell was open before hm was updated, open a new one"
            ),
            Some(s) => s.last(&self.cwd).cloned().map_err(anyhow::Error::msg),
        }
    }

    /// Says which step a request is about, in a line: it may not be the one
    /// the user has in mind.
    fn about(&mut self, what: &str, step: &str) -> io::Result<()> {
        const MOST: usize = 60;
        let Some(tty) = &mut self.tty else {
            return Ok(());
        };
        let mut step = prose(step);
        if step.chars().count() > MOST {
            step = step.chars().take(MOST).chain(['…']).collect();
        }
        say(tty, self.st, &format!("{what}: {step}"))
    }

    /// Keeps a step, and returns its id. Failing that the command still
    /// runs: only a follow-up needs it.
    fn keep(
        &mut self,
        ask: &Ask,
        cmd: &str,
        executed: Option<&str>,
        action: model::Action,
        tier: Tier,
    ) -> Option<String> {
        let session = self.session.as_mut()?;
        match session.add(&ask.name, cmd, executed, action, tier, &self.cwd) {
            Ok(id) => id,
            Err(e) => {
                complain(&format!("-c will not know of this command: {e}"));
                None
            }
        }
    }

    /// `hm --exit`: a command that the hook was given has ended.
    fn ended(mut self, id: &str, code: i32) -> anyhow::Result<ExitCode> {
        let ran = std::env::var("HM_RAN").ok();
        let Some(session) = &mut self.session else {
            return Ok(ExitCode::SUCCESS);
        };
        let there = Route {
            zsh: hook::is_zsh(),
            to_prompt: true,
            names: self.names.as_deref(),
        };
        let entered = ran
            .as_deref()
            .map(|cmd| (cmd, hook::prompt_tier(cmd, there)));
        let step = session.finish(id, code, entered, &self.cwd)?;
        // One that was entered at the prompt is the user's own to mend.
        if ran.is_some() {
            return Ok(ExitCode::SUCCESS);
        }
        let Some(step) = step else {
            return Ok(ExitCode::SUCCESS);
        };
        match self.after_failure(&step, code)? {
            Some(ask) => self.ask(ask),
            None => Ok(ExitCode::SUCCESS),
        }
    }

    /// `hm --fix`.
    fn fix(mut self, read_only: bool) -> anyhow::Result<ExitCode> {
        let step = self.last()?;
        match step.exit_code {
            None => anyhow::bail!(
                "the last command was stopped, or is still running: {}",
                prose(&step.request)
            ),
            Some(0) => anyhow::bail!("the last command did not fail: {}", prose(&step.request)),
            Some(code) => {
                let how = format!("{} ({})", step.request, failure::describe(code));
                self.about("fixing", &how)?;
            }
        }
        self.ask(fixed(step, read_only))
    }

    /// Asks what to do about a command that failed. Returns the request for
    /// a fix if that is the answer.
    fn after_failure(&mut self, step: &Step, code: i32) -> anyhow::Result<Option<Ask>> {
        let cmd = step.executed.as_deref().unwrap_or(&step.command);
        // In a pipe or a script there may be nobody to ask, and in a pager's
        // terminal there is no room to.
        if !failure::worth_asking(cmd, code) || !io::stdout().is_terminal() {
            return Ok(None);
        }
        let Some(tty) = &mut self.tty else {
            return Ok(None);
        };
        match remedy(tty, &failure::describe(code))? {
            Remedy::Fix => Ok(Some(fixed(step.clone(), false))),
            Remedy::Prompt => {
                let ask = Ask {
                    req: Request {
                        text: step.request.clone(),
                        follow_up: false,
                        read_only: false,
                    },
                    name: step.request.clone(),
                    after: None,
                };
                self.leave_at_prompt(&ask, cmd, None, step.tier)?;
                Ok(None)
            }
            Remedy::Nothing => Ok(None),
        }
    }

    /// Asks, and carries out what the user decides. Without a hook the
    /// command runs here, so a fix for it is asked for here too.
    fn ask(mut self, mut ask: Ask) -> anyhow::Result<ExitCode> {
        loop {
            match self.once(&ask)? {
                End::Done(code) => return Ok(code),
                End::Ran(step, code) => {
                    if let Some(step) = step
                        && let Some(fix) = self.after_failure(&step, code)?
                    {
                        ask = fix;
                        continue;
                    }
                    return Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)));
                }
            }
        }
    }

    fn once(&mut self, ask: &Ask) -> anyhow::Result<End> {
        let req = &ask.req;
        let names = self.names.clone();
        let to = Route {
            zsh: self.hook.as_ref().is_some_and(|h| h.zsh),
            to_prompt: self.cfg.confirm == Confirm::Prompt,
            names: names.as_deref(),
        };
        let mut ctx = context::build()?;
        if let Some(names) = to.names {
            ctx.own = names.named_in(&ask.name);
        }
        if let (Some(_), Some(session)) = (&ask.after, &self.session) {
            ctx.session.clone_from(&session.steps);
        }
        // Test hook: HM_FAKE_PROPOSAL holds a Proposal as JSON, so the menu can be
        // driven on a pty (tests/pty.sh) without a model or a key.
        let (provider, mut proposal) = match std::env::var("HM_FAKE_PROPOSAL") {
            Ok(json) => {
                drop(self.tty.as_mut().map(|t| Thinking::new(t)));
                (None, with_gaps(serde_json::from_str(&json)?))
            }
            Err(_) => {
                let p = provider::from_config(&self.cfg.provider)?;
                let proposal = propose(&*p, req, &ctx, self.tty.as_mut(), to)?;
                (Some(p), proposal)
            }
        };
        let mut risk = capped(req, &proposal, to)?;
        Self::add_warnings(&mut proposal, ask, to, self.print_only);

        if let Some(started) = self.time_from.take() {
            let secs = started.elapsed().as_secs_f64();
            say_err(&format!("hm: {secs:.2}s to input"));
        }
        let hooked = self.hook.is_some();
        loop {
            let Some(tty) = &mut self.tty else {
                self.print(&proposal, &risk)?;
                return Ok(End::Done(ExitCode::SUCCESS));
            };
            if !hooked && hook::changes_shell(&proposal.command) {
                let shell = std::env::var("SHELL").unwrap_or_default();
                let mac = cfg!(target_os = "macos");
                proposal.warnings.push(no_hook(&shell, mac));
            }
            let outcome = if self.cfg.confirm == Confirm::Prompt {
                prompt(tty, &proposal, &risk)?
            } else {
                menu(tty, &proposal, &risk)?
            };

            match outcome {
                Outcome::Run(cmd) => return self.run(ask, &cmd, risk.tier, to),
                Outcome::Prompt(cmd) => {
                    self.leave_at_prompt(ask, &cmd, proposal.first_gap(), risk.tier)?;
                    return Ok(End::Done(ExitCode::SUCCESS));
                }
                Outcome::Copy(cmd) => {
                    self.copy(ask, &cmd, risk.tier)?;
                    return Ok(End::Done(ExitCode::SUCCESS));
                }
                Outcome::Refine(change) => {
                    let Some(provider) = &provider else {
                        anyhow::bail!("refine needs a model; unset HM_FAKE_PROPOSAL");
                    };
                    let again = provider::refine(req, &proposal.command, &change);
                    proposal = propose(&**provider, &again, &ctx, Some(tty), to)?;
                    risk = capped(req, &proposal, to)?;
                    Self::add_warnings(&mut proposal, ask, to, self.print_only);
                }
                Outcome::Quit => return Ok(End::Done(ExitCode::SUCCESS)),
            }
        }
    }

    /// Warns of what hm itself can tell is wrong with a command.
    fn add_warnings(p: &mut Proposal, ask: &Ask, to: Route, print_only: bool) {
        warn_of_repeat(p, ask);
        let missing = installed::missing(p, to);
        let warning = if !missing.is_empty() {
            installed::warning(&missing, p, to)
        } else if programs::installs(p) && !asks_to_install(&ask.name) {
            "this only installs what it takes; ask again after it".into()
        } else {
            return;
        };
        // `-n` shows no other warning, but without this one its output would
        // pass for a command that does what was asked.
        if print_only {
            say_err(&format!("hm: {}", prose(&warning)));
        }
        p.warnings.insert(0, warning);
    }

    fn run(&mut self, ask: &Ask, cmd: &str, tier: Tier, to: Route) -> anyhow::Result<End> {
        let action = Action::to_run(cmd, to);
        let hook = self.hook.take();
        let hooked = hook.is_some();
        // What is entered at the prompt is known once it has been: the hook
        // reports it.
        let at_prompt = hooked && action == Action::Shell;
        let executed = (!at_prompt).then_some(cmd);
        let id = self.keep(ask, cmd, executed, model::Action::Run, tier);
        if let Some(hook) = hook {
            hook.send(action, id.as_deref(), cmd)?;
        }
        // The others show up at the prompt at once.
        if !at_prompt && let Some(tty) = &mut self.tty {
            say(tty, self.st, RUNNING)?;
        }
        if hooked {
            return Ok(End::Done(ExitCode::SUCCESS));
        }
        let code = run::run(cmd)?;
        let step = match (&mut self.session, id) {
            (Some(session), Some(id)) => session.finish(&id, code, None, &self.cwd)?,
            _ => None,
        };
        Ok(End::Ran(step, code))
    }

    /// At the prompt with a hook, else on the clipboard. Either way the user
    /// may change it, so what ran is not known yet.
    fn leave_at_prompt(
        &mut self,
        ask: &Ask,
        cmd: &str,
        gap: Option<Range<usize>>,
        tier: Tier,
    ) -> anyhow::Result<()> {
        let Some(hook) = self.hook.take() else {
            return self.copy(ask, cmd, tier);
        };
        let id = self.keep(ask, cmd, None, model::Action::Prompt, tier);
        hook.leave(gap, id.as_deref(), cmd)?;
        Ok(())
    }

    fn copy(&mut self, ask: &Ask, cmd: &str, tier: Tier) -> anyhow::Result<()> {
        self.keep(ask, cmd, None, model::Action::Prompt, tier);
        let Some(tty) = &mut self.tty else {
            return Ok(());
        };
        match run::copy(cmd) {
            Ok(tool) => {
                let said = format!("copied to the clipboard with {tool}; paste to run");
                say(tty, self.st, &said)?;
            }
            Err(e) => {
                if print_command(cmd)? {
                    say(tty, self.st, NOT_EXACT)?;
                }
                say(tty, self.st, &e.to_string())?;
            }
        }
        Ok(())
    }

    /// `-n`, or no terminal: the command on stdout.
    fn print(&self, proposal: &Proposal, risk: &Risk) -> io::Result<()> {
        if print_command(&proposal.command)? {
            say_err(&format!("hm: {NOT_EXACT}"));
        }
        // No terminal to show the menu on, but a person may be reading stderr:
        // the warnings and the gaps go there, folded and escaped as the menu
        // would show them.
        if self.print_only {
            return Ok(());
        }
        if risk.tier != Tier::Read {
            say_err(&format!("  {}", badge(risk, None)));
        }
        for w in &proposal.warnings {
            say_err(&format!("  ⚠ {}", prose(w)));
        }
        if !proposal.placeholders.is_empty() {
            say_err(&format!(
                "  fill in: {}",
                prose(&proposal.placeholders.join(", "))
            ));
        }
        Ok(())
    }
}

/// The request for a command in place of one that failed.
fn fixed(step: Step, read_only: bool) -> Ask {
    Ask {
        req: provider::fix(&step, read_only),
        name: step.request.clone(),
        after: Some(step),
    }
}

/// The model is told not to run the last command again if that changed
/// something, or failed. If it does, the user should know.
fn warn_of_repeat(p: &mut Proposal, ask: &Ask) {
    let Some(last) = &ask.after else { return };
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let ran = words(last.executed.as_deref().unwrap_or(&last.command));
    let new = words(&p.command);
    if new == ran && last.exit_code.is_some_and(|c| c != 0) {
        p.warnings.push("this is the command that failed".into());
    } else if last.tier != Tier::Read && has_command(&new, &ran) {
        p.warnings
            .push("this runs the last command again, and that one changes something".into());
    }
}

/// Whether an install is what the user is after, going by their words.
fn asks_to_install(request: &str) -> bool {
    let start = ["install", "reinstall", "upgrad", "updat", "add", "set"];
    let request = request.to_lowercase();
    let mut words = request.split(|c: char| !c.is_alphanumeric());
    words.any(|w| start.iter().any(|s| w.starts_with(s)))
}

/// Whether `line` has `cmd` in it, whole: `mkdir abc` does not have `mkdir a`.
fn has_command(line: &str, cmd: &str) -> bool {
    let ends = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || ";|&()<>{}'\"`".contains(c));
    line.match_indices(cmd).any(|(i, _)| {
        ends(line[..i].chars().next_back()) && ends(line[i + cmd.len()..].chars().next())
    })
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
        assert!(parse(&["--init", "bash"]).unwrap().init.is_some());
        assert!(parse(&["--nudge", "x"]).is_err());
        assert!(parse(&["--config"]).unwrap().config);
        assert!(parse(&["--config", "x"]).is_err());
        assert!(parse(&["--exit", "1"]).is_err());
        assert!(parse(&["--step", "a"]).is_err());
        let cli = parse(&["--exit", "1", "--step", "a"]).unwrap();
        assert_eq!((cli.exit, cli.step.as_deref()), (Some(1), Some("a")));
        assert!(parse(&["--exit", "1", "--step", "a", "x"]).is_err());
    }

    /// Gives these commands in turn, and keeps what it was asked.
    struct Script {
        commands: std::cell::RefCell<Vec<&'static str>>,
        asked: std::cell::RefCell<Vec<String>>,
    }

    impl Provider for Script {
        fn propose(
            &self,
            req: &Request,
            _: &Context,
            _: &mut dyn Host,
        ) -> Result<Proposal, provider::Error> {
            self.asked.borrow_mut().push(req.text.clone());
            let mut commands = self.commands.borrow_mut();
            if commands.is_empty() {
                return Err(provider::Error::Parse("no more".into()));
            }
            Ok(Proposal {
                command: commands.remove(0).into(),
                explanation: String::new(),
                warnings: vec![],
                placeholders: vec![],
            })
        }
    }

    /// The command that comes of these, its warnings, and what was asked.
    fn proposed(commands: &[&'static str], ro: bool) -> (String, String, Vec<String>) {
        proposed_for("x", commands, ro)
    }

    fn proposed_for(
        text: &str,
        commands: &[&'static str],
        ro: bool,
    ) -> (String, String, Vec<String>) {
        let script = Script {
            commands: commands.to_vec().into(),
            asked: vec![].into(),
        };
        let req = Request {
            text: text.into(),
            follow_up: false,
            read_only: ro,
        };
        let p = propose(&script, &req, &Context::default(), None, Route::default()).unwrap();
        (p.command, p.warnings.join("; "), script.asked.into_inner())
    }

    #[test]
    fn a_program_that_is_not_here_goes_back_once() {
        let (cmd, warnings, asked) = proposed(&["ls | sort"], false);
        assert_eq!((cmd.as_str(), asked.len()), ("ls | sort", 1));
        assert_eq!(warnings, "");

        let (cmd, _, asked) = proposed(&["hm-no-such x", "ls"], false);
        assert_eq!((cmd.as_str(), asked.len()), ("ls", 2));
        assert!(asked[1].contains("it needs `hm-no-such`, not found"));
        assert!(asked[1].contains("propose the command that installs"));

        let (cmd, _, asked) = proposed(&["hm-no-such x", "hm-none x", "ls"], false);
        assert_eq!((cmd.as_str(), asked.len()), ("hm-none x", 2));

        let (cmd, _, _) = proposed(&["hm-no-such x", "brew install such"], false);
        assert_eq!(cmd, "brew install such");

        // The second try failed: the first is still worth showing.
        assert_eq!(proposed(&["hm-no-such x"], false).0, "hm-no-such x");
    }

    #[test]
    fn a_program_the_user_named_is_not_replaced_in_silence() {
        let warnings = |text, second| proposed_for(text, &["hm-no-such x", second], false).1;
        assert!(warnings("sizes with hm-no-such", "ls").contains("`hm-no-such` was not found"));
        assert_eq!(warnings("show the sizes", "ls"), "");
        assert_eq!(warnings("sizes with hm-no-such", "brew install such"), "");
    }

    #[test]
    fn an_install_that_was_asked_for_is_told_from_one_that_was_not() {
        assert!(asks_to_install("Install jq"));
        assert!(asks_to_install("please update node"));
        assert!(!asks_to_install("make scan.pdf searchable"));
    }

    #[test]
    fn under_ro_nothing_is_installed() {
        let (cmd, _, asked) = proposed(&["rm x; ls", "ls"], true);
        assert_eq!((cmd.as_str(), asked.len()), ("ls", 2));
        assert!(asked[1].contains("it must only read"));
        assert!(!asked[1].contains("not found on this machine"));

        let (_, _, asked) = proposed(&["hm-no-such x", "ls"], true);
        assert!(asked[1].contains("it must only read"));
        assert!(asked[1].contains("not found on this machine"));
        assert!(!asked[1].contains("installs what"));
    }

    #[test]
    fn a_command_run_twice_is_pointed_out() {
        let warned = |tier, code, ran: &str, new: &str| {
            let step = Step {
                id: String::new(),
                request: "x".into(),
                command: ran.into(),
                executed: Some(ran.into()),
                cwd: PathBuf::new(),
                tier,
                action: model::Action::Run,
                exit_code: code,
                at: String::new(),
            };
            let mut p: Proposal =
                serde_json::from_value(serde_json::json!({"command": new, "explanation": ""}))
                    .unwrap();
            warn_of_repeat(&mut p, &fixed(step, false));
            p.warnings.pop().unwrap_or_default()
        };
        let write = Tier::WriteWide;
        assert!(warned(write, Some(0), "rm  a", "ls; rm a").contains("again"));
        assert!(warned(Tier::Read, Some(1), "ls x", "ls x").contains("failed"));
        assert_eq!(warned(Tier::Read, Some(0), "ls", "ls | wc -l"), "");
        assert_eq!(warned(write, Some(1), "rm a", "rm -f b"), "");
        assert!(warned(write, Some(0), "rm a", "(ls;rm a)|cat").contains("again"));
        assert!(warned(write, Some(0), "rm a", "rm a b").contains("again"));
        for new in ["mkdir abc", "mkdir a/b", "mkdir a.txt", "xmkdir a"] {
            assert_eq!(warned(write, Some(0), "mkdir a", new), "", "{new}");
        }
    }

    #[test]
    fn the_hook_goes_in_the_file_that_the_shell_reads() {
        assert!(no_hook("/bin/zsh", true).ends_with("(hm --init zsh)\" to ~/.zshrc"));
        assert!(no_hook("/bin/bash", true).ends_with("to ~/.bash_profile"));
        assert!(no_hook("/usr/bin/bash", false).ends_with("to ~/.bashrc"));
        for other in ["/usr/bin/fish", ""] {
            assert!(no_hook(other, true).contains("from zsh or bash"), "{other}");
        }
    }
}
