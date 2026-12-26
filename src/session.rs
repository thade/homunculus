//! What ran in this terminal: the last few steps, in
//! `~/.homunculus/sessions/<id>.jsonl`. `hm -c` and `hm --fix` build on the
//! last one. See docs/data_model.md.

use std::fs::{self, DirBuilder, File};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{Action, Step, Tier};
use crate::redact::redact;
use crate::risk;

/// The steps of one terminal. A new or unreadable one is empty.
pub struct Session {
    path: PathBuf,
    /// Steps kept. Zero disables reading and writing.
    limit: usize,
    pub steps: Vec<Step>,
}

/// The id: what the shell hook says in `HM_SESSION`, or without the hook the
/// shell that started hm and its terminal. `None` with a hook that is too old
/// to say: the parent is a subshell then, and gone after this command.
pub fn id_from_env(hooked: bool) -> Option<String> {
    let id = match std::env::var("HM_SESSION") {
        Ok(id) => id,
        Err(_) if hooked => return None,
        // SAFETY: getppid only returns a number.
        Err(_) => format!("{}-{}", unsafe { libc::getppid() }, tty_name()),
    };
    // It becomes a file name.
    let safe = |c: char| if c.is_ascii_alphanumeric() { c } else { '-' };
    let id: String = id.chars().map(safe).take(80).collect();
    (!id.is_empty()).then_some(id)
}

/// Of whichever standard stream is a terminal.
fn tty_name() -> String {
    let mut buf = [0; 128];
    for fd in 0..3 {
        // SAFETY: ttyname_r writes at most the length it is given.
        if unsafe { libc::ttyname_r(fd, buf.as_mut_ptr(), buf.len() - 1) } == 0 {
            // SAFETY: the last byte is still NUL, so the string ends in `buf`.
            let name = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
            return name.to_string_lossy().replace("/dev/", "");
        }
    }
    String::new()
}

impl Session {
    pub fn load(dir: &Path, id: &str, limit: usize) -> Self {
        let path = dir.join(format!("{id}.jsonl"));
        // The limit may have been lowered since the last save. Apply it
        // before a follow-up can send any history to the provider.
        let mut steps = Vec::new();
        if limit > 0
            && let Ok(text) = fs::read_to_string(&path)
        {
            steps = text
                .lines()
                .rev()
                .filter_map(|l| serde_json::from_str(l).ok())
                .take(limit)
                .collect();
            steps.reverse();
        }
        Self { path, limit, steps }
    }

    /// Adds a step with the tier shown in the menu. `executed` is what ran,
    /// if known. Returns its id, or `None` if steps are not kept.
    pub fn add(
        &mut self,
        request: &str,
        command: &str,
        executed: Option<&str>,
        action: Action,
        tier: Tier,
        cwd: &Path,
    ) -> io::Result<Option<String>> {
        if self.limit == 0 {
            return Ok(None);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let id = format!("{:x}", now.as_micros());
        self.steps.push(Step {
            id: id.clone(),
            request: redact(request),
            command: redact(command),
            executed: executed.map(redact),
            cwd: tidy(cwd),
            tier,
            action,
            exit_code: None,
            at: utc(now.as_secs()),
        });
        self.save()?;
        Ok(Some(id))
    }

    /// Notes how a step ended. `ran` is the line entered at the prompt
    /// and its tier in that shell. `cwd` is the folder the shell is in.
    /// Returns the step, unless there is no such step.
    pub fn finish(
        &mut self,
        id: &str,
        exit_code: i32,
        ran: Option<(&str, Tier)>,
        cwd: &Path,
    ) -> io::Result<Option<Step>> {
        let Some(step) = self.steps.iter_mut().find(|s| s.id == id) else {
            return Ok(None);
        };
        if let Some((ran, tier)) = ran {
            // The line may have been cleared and another one typed.
            if !same_program(&step.command, ran) {
                return Ok(None);
            }
            step.executed = Some(redact(ran));
            // What hm entered itself keeps the tier that the user saw.
            step.tier = if step.action == Action::Run {
                step.tier.max(tier)
            } else {
                tier
            };
            // It may have been a `cd`, and what follows starts from there.
            step.cwd = tidy(cwd);
        }
        // Stopped with Ctrl-C: how it would have ended is not known. A hook
        // does not get to report that.
        step.exit_code = (exit_code != 130).then_some(exit_code);
        let step = step.clone();
        self.save()?;
        Ok(Some(step))
    }

    /// The step to build on, or why there is none.
    pub fn last(&self, cwd: &Path) -> Result<&Step, String> {
        if self.limit == 0 {
            return Err("steps are not kept: session_steps is 0 in config.toml".into());
        }
        let Some(step) = self.steps.last() else {
            return Err("hm has not run anything in this terminal yet".into());
        };
        if step.executed.is_none() {
            return Err(format!(
                "hm does not know if the last command was run, or changed first: {}",
                step.request
            ));
        }
        if step.cwd != tidy(cwd) {
            return Err(format!(
                "the last command was run in another folder; go there first: {}",
                step.cwd.display()
            ));
        }
        Ok(step)
    }

    /// Written whole and moved into place, so that a reader sees all of it.
    fn save(&mut self) -> io::Result<()> {
        let extra = self.steps.len().saturating_sub(self.limit);
        self.steps.drain(..extra);
        if let Some(dir) = self.path.parent() {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            // Once per terminal is often enough.
            if !self.path.exists() {
                remove_closed(dir);
            }
        }
        let tmp = self.path.with_extension(format!("{}", std::process::id()));
        let written = self.write(&tmp).and_then(|()| fs::rename(&tmp, &self.path));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
    }

    fn write(&self, to: &Path) -> io::Result<()> {
        let mut file = File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(to)?;
        for step in &self.steps {
            writeln!(file, "{}", serde_json::to_string(step)?)?;
        }
        Ok(())
    }
}

/// Removes the files of terminals that are gone. An id starts with the process
/// id of its shell and ends with a random number, so no other shell will ever
/// use it again. Any other file is left alone.
fn remove_closed(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name
            .to_str()
            .filter(|n| n.ends_with(".jsonl"))
            .and_then(|n| n.split_once('-'))
            .and_then(|(pid, _)| pid.parse::<libc::pid_t>().ok())
            .filter(|pid| *pid > 0);
        if pid.is_some_and(is_gone) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Whether no process has this id. One of another user's counts as there.
fn is_gone(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 only checks, and sends nothing.
    let found = unsafe { libc::kill(pid, 0) } == 0;
    !found && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// The folder as it is written, so that one with a secret in its name still
/// compares equal.
fn tidy(cwd: &Path) -> PathBuf {
    redact(&cwd.to_string_lossy()).into()
}

/// Whether what was entered is the command that was left at the prompt, with
/// changes or without: it names the same first program. `command` is as it was
/// kept, without its secrets.
fn same_program(command: &str, ran: &str) -> bool {
    command == redact(ran)
        || risk::first_program(command)
            .is_some_and(|program| risk::first_program(ran).as_ref() == Some(&program))
}

/// `2026-10-23T14:02:11Z`, from seconds since 1970.
fn utc(secs: u64) -> String {
    let (days, s) = (secs / 86_400, secs % 86_400);
    // Counts from 1 March 0000, so that a leap day comes last.
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        s / 3_600,
        s / 60 % 60,
        s % 60
    )
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("hm-ses-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }
        fn open(&self, limit: usize) -> Session {
            Session::load(&self.0, "t", limit)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn run(s: &mut Session, cmd: &str) -> String {
        s.add(
            "do it",
            cmd,
            Some(cmd),
            Action::Run,
            risk::assess(cmd).tier,
            Path::new("/w"),
        )
        .unwrap()
        .unwrap()
    }

    #[test]
    fn steps_last_and_the_oldest_go_first() {
        let dir = Dir::new("last");
        for n in 0..5 {
            run(&mut dir.open(3), &format!("echo {n}"));
        }
        let s = dir.open(3);
        let commands: Vec<_> = s.steps.iter().map(|s| s.command.as_str()).collect();
        assert_eq!(commands, ["echo 2", "echo 3", "echo 4"]);
        assert_eq!(s.last(Path::new("/w")).unwrap().command, "echo 4");
        // Only the user can read them, and nothing is left beside them.
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.0), 0o700);
        assert_eq!(mode(&dir.0.join("t.jsonl")), 0o600);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn a_lower_limit_applies_before_the_next_save() {
        let dir = Dir::new("reduced");
        for cmd in ["date", "pwd", "ls"] {
            run(&mut dir.open(3), cmd);
        }
        let path = dir.0.join("t.jsonl");
        writeln!(File::options().append(true).open(path).unwrap(), "bad line").unwrap();
        let s = dir.open(2);
        assert_eq!(
            s.steps
                .iter()
                .map(|s| s.command.as_str())
                .collect::<Vec<_>>(),
            ["pwd", "ls"]
        );
        assert!(dir.open(0).steps.is_empty());
    }

    #[test]
    fn an_exit_code_lands_on_its_step() {
        let dir = Dir::new("exit");
        let first = run(&mut dir.open(9), "false");
        run(&mut dir.open(9), "rm x");
        let step = dir.open(9).finish(&first, 1, None, Path::new("/other"));
        assert_eq!(step.unwrap().unwrap().exit_code, Some(1));
        let s = dir.open(9);
        assert_eq!(s.steps[0].exit_code, Some(1));
        assert_eq!(s.steps[0].cwd, Path::new("/w"));
        assert_eq!(s.steps[1].exit_code, None);
        assert_eq!(s.steps[1].tier, Tier::WriteWide);
        assert!(
            dir.open(9)
                .finish("nope", 1, None, Path::new("/"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_command_that_was_stopped_did_not_fail() {
        let dir = Dir::new("stopped");
        let id = run(&mut dir.open(9), "sleep 9");
        let step = dir.open(9).finish(&id, 130, None, Path::new("/w"));
        assert_eq!(step.unwrap().unwrap().exit_code, None);
        assert_eq!(dir.open(9).steps[0].exit_code, None);
    }

    #[test]
    fn an_edit_must_still_name_the_same_program() {
        for ran in [
            "echo ls",
            "echo $(ls)",
            "pwd; ls",
            "cat f | ls",
            "sudo echo ls",
            "command -v ls",
            "command -pv ls",
            "./sudo ls",
            "echo 'ls -l'",
            "x=ls other",
            "./ls",
        ] {
            assert!(!same_program("ls -lah", ran), "{ran}");
        }
        for ran in [
            "ls /tmp",
            "sudo -u root ls /tmp",
            "LC_ALL=C ls -l | head",
            "command 'ls' /tmp",
            "env LANG=C ls /tmp",
        ] {
            assert!(same_program("ls <dir>", ran), "{ran}");
        }
        assert!(!same_program("sudo ls", "sudo pwd"));
        assert!(!same_program("$cmd a", "$other a"));
        assert!(same_program("export X=1", "export X=2"));
        assert!(same_program("a=1", "a=1"));
        for (left, ran) in [
            (
                "for f in <dir>/*; do echo $f; done",
                "for f in src/*; do echo $f; done",
            ),
            (
                "while read -r x; do echo $x; done < <file>",
                "while read -r x; do echo $x; done < f",
            ),
            (
                "if [ -f <file> ]; then cat <file>; fi",
                "if [ -f a ]; then cat a; fi",
            ),
            ("(cd <dir> && ls)", "(cd /tmp && ls -l)"),
            ("{ ls <dir>; pwd; }", "{ ls /; pwd; }"),
            ("[ -f <file> ] && echo yes", "[ -f a ] && echo yes"),
            ("TOKEN=<token>", "TOKEN=abc"),
        ] {
            assert!(same_program(left, ran), "{left}");
        }
        for ran in [
            "ls",
            "for f in *; do rm $f; done",
            "while true; do echo; done",
            "(echo)",
        ] {
            assert!(
                !same_program("for f in <dir>/*; do echo $f; done", ran),
                "{ran}"
            );
        }
        assert!(!same_program("A=<x>", "B=1"));
    }

    #[test]
    fn a_line_with_a_secret_is_known_again() {
        for cmd in [
            "API_KEY=a1b2c3d4e5f6",
            "for u in a b; do curl -H \"X-Api-Key: a1b2c3d4\" h/$u; done",
        ] {
            let kept = redact(cmd);
            assert_ne!(kept, cmd);
            assert!(same_program(&kept, cmd), "{kept}");
        }
    }

    #[test]
    fn what_was_entered_at_the_prompt_is_what_counts() {
        let dir = Dir::new("prompt");
        let left = |s: &mut Session, cmd: &str| {
            s.add("go", cmd, None, Action::Prompt, Tier::Read, Path::new("/w"))
                .unwrap()
                .unwrap()
        };
        let mut s = dir.open(9);
        let id = left(&mut s, "ls <dir>");
        assert!(
            s.last(Path::new("/w"))
                .unwrap_err()
                .contains("does not know")
        );
        // Something else was typed instead.
        assert!(
            s.finish(&id, 0, Some(("echo ls", Tier::Read)), Path::new("/w"))
                .unwrap()
                .is_none()
        );
        assert!(s.last(Path::new("/w")).is_err());
        s.finish(
            &id,
            0,
            Some(("sudo ls /root", Tier::Privileged)),
            Path::new("/w"),
        )
        .unwrap();
        let step = s.last(Path::new("/w")).unwrap();
        assert_eq!(step.executed.as_deref(), Some("sudo ls /root"));
        assert_eq!(step.tier, Tier::Privileged);
        // After a `cd`, the next step starts where it went.
        let id = left(&mut s, "cd /tmp");
        s.finish(&id, 0, Some(("cd /tmp", Tier::Read)), Path::new("/tmp"))
            .unwrap();
        assert!(s.last(Path::new("/tmp")).is_ok());
    }

    #[test]
    fn the_files_of_closed_terminals_go() {
        let dir = Dir::new("closed");
        fs::create_dir_all(&dir.0).unwrap();
        let mut child = std::process::Command::new("true").spawn().unwrap();
        child.wait().unwrap();
        let closed = format!("{}-ttys001-123.jsonl", child.id());
        // This process, one of root's, and files that are not ours to judge.
        let open = format!("{}-ttys002-7.jsonl", std::process::id());
        let kept = [
            &open,
            "1-x-1.jsonl",
            "notes.jsonl",
            "-5-x.jsonl",
            "0-x.jsonl",
        ];
        let not_a_step = format!("{}-notes.txt", child.id());
        for name in kept.iter().copied().chain([&*closed, &*not_a_step]) {
            fs::write(dir.0.join(name), "").unwrap();
        }
        run(&mut dir.open(9), "ls");
        assert!(!dir.0.join(&closed).exists());
        for name in kept.iter().copied().chain([&*not_a_step, "t.jsonl"]) {
            assert!(dir.0.join(name).exists(), "{name}");
        }
        // Not looked for again in the same terminal.
        fs::write(dir.0.join(&closed), "").unwrap();
        run(&mut dir.open(9), "ls");
        assert!(dir.0.join(&closed).exists());
    }

    #[test]
    fn there_may_be_nothing_to_build_on() {
        let dir = Dir::new("none");
        let here = Path::new("/w");
        assert!(
            dir.open(9)
                .last(here)
                .unwrap_err()
                .contains("not run anything")
        );
        run(&mut dir.open(9), "ls");
        let elsewhere = dir.open(9).last(Path::new("/x")).unwrap_err();
        assert!(elsewhere.ends_with(": /w"), "{elsewhere}");
        assert!(
            dir.open(0)
                .last(here)
                .unwrap_err()
                .contains("session_steps")
        );
        // Kept off, nothing is written.
        let off = Dir::new("off");
        let id = off
            .open(0)
            .add("x", "ls", Some("ls"), Action::Run, Tier::Read, here);
        assert!(id.unwrap().is_none() && !off.0.exists());
    }

    #[test]
    fn no_secret_is_written() {
        let dir = Dir::new("secret");
        let cmd = "curl --token hunter2 h";
        let mut s = dir.open(9);
        let id = s
            .add(
                cmd,
                cmd,
                Some(cmd),
                Action::Run,
                Tier::WriteWide,
                Path::new("/password=hunter2"),
            )
            .unwrap()
            .unwrap();
        s.finish(
            &id,
            0,
            Some((cmd, Tier::WriteWide)),
            Path::new("/password=hunter2"),
        )
        .unwrap();
        let text = fs::read_to_string(dir.0.join("t.jsonl")).unwrap();
        assert!(!text.contains("hunter2"), "{text}");
        assert!(s.last(Path::new("/password=hunter2")).is_ok());
    }

    #[test]
    fn a_bad_line_does_not_lose_the_rest() {
        let dir = Dir::new("bad");
        run(&mut dir.open(9), "ls");
        let path = dir.0.join("t.jsonl");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{{\"id\":1}}\nnot json\n{text}")).unwrap();
        assert_eq!(dir.open(9).steps.len(), 1);
    }

    #[test]
    fn dates() {
        for (secs, want) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_792_764_131, "2026-10-23T14:02:11Z"),
            (4_107_542_399, "2100-02-28T23:59:59Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(utc(secs), want);
        }
    }
}
