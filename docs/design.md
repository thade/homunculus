# homunculus (`hm`) — design

Natural language → shell command → one-keypress confirm. Rust, macOS + Linux.

What sets it apart from `gh copilot suggest`, Warp AI, `ai-shell` and the like: risk tiers
decided by a parser rather than the model, execution in the parent shell so `cd` and
history work, and a per-host knowledge store (planned). Scope decisions should favour those three.

This describes what is built. What is not is marked **Planned**, or is in [future.md](future.md).

## Flow

```
request ─▶ context (host, tools, cwd, listing, session with -c) ─▶ model
        ─▶ proposed command ─▶ risk check ─▶ menu ─▶ run / prompt / copy / refine
        ─▶ on failure: post-run menu (fix / prompt / dismiss)
```

## CLI

```
hm "<request>"        propose a command, show menu
hm -c "<request>"     follow-up (--continue); previous command in context
hm --fix              retry last failed command with its exit code
hm -n "<request>"     print command only (non-tty / scripting)
hm --ro "<request>"   cap at read-only tier
hm --init <shell>     print shell hook (zsh, bash)
hm --config           print the settings in use, without the API key
hm --exit <code> --step <id>   called by the hook after a command; records the exit code
hm --nudge            called by the bash hook; see Shell integration
hm --time-to-input …  also print seconds from launch to the menu (or to the command with -n)
```

Everything other than the request is a flag, never a subcommand, so a request that starts with "fix" or "init" (`hm fix the wifi`) is still a request. `-c`, `--fix`, `--init`, `--config`, `--exit` and `--nudge` are mutually exclusive.

Flags go before the request. Everything from the first request word on is request text, so `hm show matches with grep -n` keeps the `-n`, and `hm find x --ro` sends `--ro` as text rather than applying it. A first word starting with `-` that is not a known flag is an error.

## Menu

```
$ hm "find all videos in this folder"
  find . -type f \( -iname '*.mkv' -o -iname '*.avi' -o -iname '*.mov' \)
  ✓ read-only
  [⏎] run  [r] refine  [?] explain  [c] copy  [Tab] to prompt  [q] quit
./holiday.mkv
./talks/keynote 2024.mov
… (14 files)

$ hm -c "convert them all to mp4"
  find . -type f \( -iname '*.mkv' -o -iname '*.avi' -o -iname '*.mov' \) -print0 |
    while IFS= read -r -d '' f; do ffmpeg -n -i "$f" "${f%.*}.mp4" </dev/null; done
  ⚠ write-wide: writes media files
  [y] run  [r] refine  [?] explain  [c] copy  [Tab] to prompt  [q] quit
```

Follow-ups build on the previous *command* when it was read-tier: "them" means "re-run that find and act on each result". This handles spaces in names and files that changed since. If the previous command wrote anything (a rename, a conversion), the model is told to build on the read-only part before the first write and not to run the write again unless asked to. If the proposal has the whole of that command in it all the same, the menu warns.

A step is kept once a command leaves the menu (run, Tab, copy), not for `q` or `-n` (`src/session.rs`). Each records the cwd it ran in, or for one entered at the prompt, such as a `cd`, the cwd after it. `hm -c` refuses to build on a step from a different cwd and says which. A step whose command went to the prompt (Tab) records the line the user entered there; if that names another program, was given up, or the command went to the clipboard, what ran is unknown and `hm -c` will not build on it. `hm -c` and `--fix` first say in a dim line which request they are about (`after: find all videos`).

When a command fails, a menu offers `f` to ask the model for another, Tab to put the command at the prompt, and Enter to leave it (`remedy` in `src/ui/menu.rs`). The model gets the exit code and is told that the output was not kept, so it may propose a read-only command that shows the cause. `hm --fix` does the same later; `hm -c "it said …"` adds what the output was. There is no menu when the code is an answer rather than a failure (`grep` and `diff` 1, `find` 1 after a folder it could not read, `timeout` 124; `src/failure.rs`), after Ctrl-C, when stdout is not a terminal, or when the user has typed on, which stays for the shell. It is not shown for a command entered at the prompt either. The cost: BSD `find` says 1 for a flag it does not know as well, so that one takes `hm --fix`. A fix is a request of its own, so `--ro` has to be given again (`hm --ro --fix`).

Loops over files always redirect stdin (`</dev/null`) so tools like ffmpeg cannot consume the list. This is a rule in the prompt, not left to the model.

A command with a gap to fill in (`ssh <host>`) never runs from the menu: Enter puts it at the prompt, as Tab does. The cursor is then right after the first gap. In zsh the gap is also selected, and what is typed or pasted takes its place; zsh itself would insert next to it, so the hook takes the gap out after the first key (`_hm_in_gap`). bash cannot do that, and the gap has to be deleted there. The gap stays on the line until then: without it `rm -rf <dir>/` would be `rm -rf /`. Further gaps are left as they are.

The menu is skipped when there is no terminal (print only). With `confirm = "prompt"`, read-only commands go straight to the prompt, shown in full; anything riskier still asks in the menu before going to the prompt.

The menu is an inline widget on `/dev/tty`, not a full-screen TUI: stdout stays free for `-n` and the hook protocol, and the user keeps their scrollback. The key logic (`src/ui/menu.rs`) is pure over a small `Terminal` trait and returns an `Outcome` (run, prompt, copy, refine, quit), so it is tested with scripted keys; `src/ui/tty.rs` is the one adapter that touches the terminal. Raw mode is entered for one keypress at a time behind a drop guard, so a panic or Ctrl-C never leaves the shell raw; keys pressed before the menu is drawn are thrown away, so nothing typed while the model was thinking can confirm a command nobody has seen, and a key held with Ctrl or Alt is not that key; `[r] refine` and the typed `yes` read a line in cooked mode so the terminal's own editing works. Anything the model wrote (the command, warnings, placeholders, the explanation) is shown with its hidden characters escaped: control characters, the Unicode spaces that are not a space, and Unicode's default-ignorable code points (bidi controls, zero-width characters, fillers, tags), so a crafted filename cannot erase, reorder or hide what the user confirms; prose keeps the zero-width joiners and variation selectors that Persian and Indic text and emoji need, which a command shows escaped since they are bytes in a path. A command with line breaks is drawn one row per line with its indent kept, each line after the first marked with a dim `↵` where a wrapped row is set in, so an indented line cannot pass for a wrapped one nor a line that reads like the badge for the badge. A run of two or more blank lines is one dim counted row (`↵ (3 blank lines)`), and a command taller than the rows left beside the badge and the key hints keeps its first and last lines on screen with one dim counted row between them (`↵ … 27 more lines …`) and the line count beside the badge, so neither blank padding nor sheer length can push the first line out of view when the key is pressed; the menu asks the terminal's height for this, as it does the width. A folded command does not run from there, since the line that matters may be one of those left out: the run key draws all of it, with every reason for its tier and a note to scroll up if it is taller than the screen, and only then asks for the key the tier needs. Where the command is printed to be pasted rather than confirmed (`-n` at a terminal, the clipboard fallback) its line breaks and tabs stay literal, and a note says when anything was escaped. Colour and weight go through one `Style`, off under `NO_COLOR` or `TERM=dumb` so the same rows read plain; the menu wraps its rows to the terminal width itself, so the tier bar runs down every line, and marks a word cut mid-way with a dim `↩` that is not part of the command. The badge gives the first three reasons for the tier, escaped like the command, since they quote it. While the model is asked, a dim `thinking…` line says so and goes when the answer is in; not with `-n`, whose terminal may belong to someone else. When a key decides, the key hints come off the screen, as the keys no longer do anything, and a command that is run gets a dim `running…` line in their place: it may take long to print anything of its own. The hints stay if something was written below them, if the width has changed since, or without colour. `[r] refine` sends the original request, the proposed command and the user's change back to the model as a new request.

## Shell integration

`eval "$(hm --init zsh)"` defines an `hm` function (`src/hook.zsh`), and `--init bash` its twin (`src/hook.bash`); this describes the first, and what bash does otherwise is below. The binary draws UI on `/dev/tty` and returns the decision on fd 3 (`src/hook.rs`): a line with the action and the step's id, then the command. A blank command is refused, on both sides of the model's answer: the shell strips the line breaks off the end of what it reads, so the line with the action would be left to run in its place. The function acts on it once the binary has exited, so job control, Ctrl-C and exit codes are the shell's own.

| action   | behaviour                                          | used for                          |
|----------|----------------------------------------------------|-----------------------------------|
| `run`    | `bash -c`, after `print -s` so the command lands in history | default                  |
| `shell`  | put on the next prompt and entered there, as if typed | `cd`, `export`, your aliases, … |
| `prompt` | put on the next prompt and left there (`print -z`) | Tab, placeholders                 |

What runs is what was read: the model writes bash and the parser reads bash, so bash runs it, not zsh under `emulate sh`, which is a third language. Only a command that is about the shell itself, or that needs an alias or a function of the user's, runs in zsh, and zsh may make something else of it: `echo "$a[$i]"` prints a value in bash and evaluates `$i` in zsh. So on this route a command is read-tier only if it is plain words and `&&`, `||`, `;` or `|` (`rate` in `src/hook.rs`); `cd "$(git rev-parse --show-toplevel)"` takes a `y`. A command the user enters from the prompt themselves is read by zsh as well. With `confirm = "prompt"` that is every command, so there one is read-tier only if it has none of the things that zsh is known to calculate with and bash is not (`src/zsh.rs`): `$a[$i]`, `printf %d "$i"`, `*(e:cmd:)`. Globs and `"$x"` pass. After Tab from the menu the badge is only about bash. It is entered at the prompt rather than `eval`ed in the function, where a sourced file's `typeset` would be local and `emulate sh` would break a `.zshrc`. `!` history is off and `#` comments are on for that one line, since the command is meant as shown: at a zsh prompt `cd x # a; b` runs `b`. `changes_shell` picks these out of the parse by command name, outside subshells; anything with `exit`, `set`, `trap` or `exec` in it stays in bash, since at the prompt `cd x || exit 1` would close the terminal. `eval` goes to the shell unless its code can be read and is not about the shell. `declare` and `readonly` do when, like `x=1`, they are all there is: with more after them they start a script. Aliases apply on this route, as they do to anything typed.

`hm` is aliased to `noglob hm`, so an unquoted `*` or `?` in a request reaches the model.

In bash, which has neither `print -z` nor `preexec`:

- A `shell` command is `eval`ed from `PROMPT_COMMAND`, which bash runs just before the next prompt and outside any function, so a sourced file can `declare` for the session. `hm` itself has returned by then, so `$?` at the prompt is its own; what was in `PROMPT_COMMAND` already sees the exit code of the command.
- For `prompt` the hook binds the command as a macro to `ESC [0n`, the key a terminal sends when asked for its status, and `hm --nudge` asks in the background once the terminal is in raw mode, which is when readline is up. Asked sooner, the answer would be echoed. `READLINE_LINE` works only inside `bind -x`, and not at all in bash 3.2. In a dumb terminal the command goes in the history instead.
- What was entered is read back from the history. bash runs several lines one at a time; they count as one step, and if they were changed what ran is not known.
- The hook is in `PROMPT_COMMAND` only while there is something to do.
- The hook is printed without its comments, which `eval` would run with `interactive_comments` off.
- There is no `noglob`, so `*` has to be quoted if it matches a file.

Nothing is captured. Piping stdout or stderr changes program behaviour (`ls` drops columns, `git` stops paging, progress bars vanish), and a pty capture does not run in the parent shell. `hm --fix` works from the exit code and the command alone. Output capture, if it ever comes, is in-binary with a pty crate (see future.md).

Editing happens in the shell's own line editor via `prompt`; there is no in-binary editor.

After `run` the function calls `hm --exit <code> --step <id>`, which notes the code and shows the menu after a failure; a fix comes back on fd 3 like any decision, so the function loops. A command left at the prompt is reported from one-shot `preexec` and `precmd` hooks, with the line that was entered in `HM_RAN` (the environment, since other users can see arguments).

Session identity is `$$`, the tty name and a random number, set when the hook loads and never exported, so tmux panes, new shells and `sudo -E` do not share a session, and a new shell with an old process id does not find that one's. The binary gets it in `HM_SESSION`. A hook from before sessions does not send it: commands still run, and nothing is kept.

Without the hook: binary runs commands as a subprocess (`bash -c`, or `sh -c` where bash is absent; terminal inherited, exit code passed through, signal deaths as 128+n, Ctrl-C left to the command), Tab and `[c]` copy to the clipboard (`pbcopy`, `wl-copy`, `xclip`, `xsel`), and a command that changes the shell carries a warning that it will not last.

## Program availability

On every run the binary looks for a fixed list of ~40 common tools on `$PATH` (ffmpeg, jq, rg, fd, docker, python3, node, gh, …; `PROBED` in `src/context.rs`) and tells the model which it found, and that a common tool missing from the list is not installed. A few milliseconds, never stale, no round trip. The model may assume POSIX/coreutils basics on top of that.

Before a proposal is shown, hm checks that the programs in it are there:

- `src/risk/programs.rs` finds them in the parse, also behind `sudo`, `xargs`, `find -exec`, `bash -c` and `$(…)`. It names only those that are sure to be needed as the machine is now, since a wrong "not found" costs a wait and trust. So it leaves out what stands beside another way (`open x || xdg-open x`), what the command looks for or puts there itself (`command -v jq`, `curl -o bin/jq`), and all that comes after an install, a `source`, a changed `PATH`, or a test of `uname`.
- `src/installed.rs` asks the shell that will run the command, with `command -v`, which runs nothing. That takes a few milliseconds and also knows the builtins: the bash of macOS has no `mapfile`. For `sudo`, the `sbin` folders count too.
- With one missing, the command goes back to the model once, to use something that is installed or else to propose only the install. The menu then says that it only installs, or, if the user had named the program, that the command does without it. If one is still missing, the menu warns of that. `-n` says so on stderr.

The user's aliases and functions count too, where the user's own shell runs the command. The hook sends them with each call and `src/names.rs` reads them:

- A command that needs one (`gst`, `deploy x`), where bash has nothing of that name, runs in the user's shell and not in bash. What bash does have stays with bash: with `alias ls='ls -G'`, `ls` is still the plain one.
- Such a command is rated with its aliases written out, as the shell would: in place of the first word, again within the result, and in the next word if the alias ends in a blank. What hm cannot follow is write-wide: a global alias of zsh, one that stands for part of a command, `eval` with one of the names in it. So is a function, since hm does not read it, but for one called `cd`, `pushd` or `popd`.
- What an alias stands for can have a secret in it. It is not shown, sent or written down, and the reason for a rating only names the alias. It comes on a file descriptor, not in the environment, where other programs could see it.
- The model hears of one only if the request has its name in it, and then only the name.

A hook from before this, in a shell that is still open, sends no names. The warning about a missing program then says that it may be one of them. What is planned is in [future.md](future.md#program-availability).

## Risk tiers

Parsed with tree-sitter-bash, not judged by the model (`src/risk/`). Model may add warnings but never lowers a tier. It also says which parts of a command are gaps to fill in, so a command with gaps is rated twice, with them filled in and as it is, and gets the higher tier: `sort <a> b` writes to `b` if `<a>` is left there. It is told to warn only of harm that the request does not make plain, since warnings on every command are soon not read; what a command covers or assumes goes in the explanation, behind `?`. Unknown commands round up. `assess` returns the tier with the reasons for it. Under `--ro` a command that is not read-tier goes back to the model once with those reasons (the same single time as for a missing program), and then `hm` refuses it, with `-n` too.

The parser alone sees command names; destructiveness often hides in flags, arguments and indirection. Rules:

- The read tier is an allowlist: a table of programs and the flags known to be safe for each. A command is read only if every program in it is in the table and every flag is on that program's list. Anything else rounds up. The contents of the table (`src/risk/table.rs`) grow from the eval corpus; the shape is fixed.
- Indirection is opaque and rounds up to write-wide at least: `bash -c`, `sh -c`, `eval`, `ssh host cmd`, `python -c`, `sudo -u`, `env`, `nohup`, `fd -x`. The two exceptions are too common in plain lookups to cost a keypress each time:
  - `xargs` and `find -exec` are read when the program they run is, with the file names they add counted as arguments nobody has seen: any number of them, any of which may be an option. So `xargs wc -l` is read, but `xargs sort` is not, as a file may be called `-ofile`; `xargs sort --` is.
  - `find -exec` hands over names that start with the folder it was given, so they are no options and `find . -exec sort {} +` is read. `-execdir` does not promise that.
  - A flag of `xargs` that is not on its own list, or a variable that could end an `-exec` early, rounds up.
- An assignment (`PATH=… ls`, `GIT_PAGER=… git log`) rounds up to write-wide, alone or before a command. Except lower-case names, which programs do not look at but for a few such as `http_proxy`; `IFS` for `read`; and a plain locale or time zone (`LC_ALL=C sort`).
- A parse error or missing node from tree-sitter rounds up to write-wide, and to privileged if a program from that tier is named anywhere in the text.
- Syntax is an allowlist too: every kind of node is either known here or rounds up, and so does any text the parser left out of its tree. The parser is looser than bash in places (`[ a & b ]`, `${x#<(cmd)}`, where a here-document ends), and those are checked by hand.
- Every word is accounted for. It is read as part of a command, a redirect, a test or a value, and one that is left over rounds up. The parser takes the words after a redirect for more of its destination, so `words_of` gathers a command's words from all the places they can be: `find . 2>/dev/null -delete` is a delete.
- One quoted word can be several: `"$@"` and `"${x[@]}"` count as any number of words.
- An unquoted value in `[ ]` rounds up. `[ -n $f ]` runs a command when `$f` is `x -o -v a[$(cmd)]`, from bash 4.2 on. `[ -n "$f" ]` is fine.
- `/dev/tcp/host/port` in a redirect is the network, and so is a path that could turn out to be that.
- Arithmetic on a variable rounds up: bash evaluates the value as an expression, so `x='a[$(rm x)]'; echo $((x))` runs `rm`. `[[ $x -eq 1 ]]`, `${a[$i]}` and `printf %n` are the same.
- An argument that could turn out to be an option rounds up, for a program that has options outside its list: `sort *` where a file is called `-ofile`.
- Damage counts, not only `sudo`: a recursive `rm`, `chmod` or `chown` on `/`, a top-level folder, the home folder, anything above that or above the current folder, or `"$dir"/*` is privileged. `.` and `..` in a path are worked out first, so `~/x/../..` counts. The same goes for getting there another way (`find ~ -delete`, `cd / && rm -rf *`, `rsync --delete` or `mv` on such a place), unless `find` has a test that leaves most files out, and for writing to a disk, `/proc`, `/sys` or the files that say who may log in or become root. So is running code from the network, however it is reached (`curl | sh`, `bash -c "$(curl …)"`, download then run).
- Redirections to a file, and `tee`, are writes.
- Known limit: the tier is about the command and not about the machine it runs on. `git status` runs the programs that a repository's own `.git/config` names, and a pager or an alias of the user's own can do anything.
- The tests rewrite every command in their lists in ways that mean the same to bash (redirects between the words, quotes, other syntax around it), and none may come out in a lower tier.
- Unknown commands and unresolvable paths default to write-wide, never read.
- **Planned:** write-local, for a command whose every written path resolves under cwd after expansion. Until then such a command is write-wide.

| tier         | examples                                   | confirm      |
|--------------|--------------------------------------------|--------------|
| read         | `find`, `ls`, `ffprobe`, `ufw status`      | ⏎            |
| write-local (planned) | writes under cwd                  | ⏎ + ⚠        |
| write-wide   | `rm -r`, writes outside cwd, `chmod -R`    | `y`          |
| privileged   | `sudo`, `dd`, `mkfs`, firewall, `curl \| sh` | type `yes`   |

## Context bundle

Every request sends a cheap, fixed bundle (`src/context.rs`): the OS, architecture and coreutils flavour, which is enough for the model to pick `stat -f` over `stat -c`; which common tools are installed; cwd; and the names of up to 60 files in it. The session goes along only with `-c` and `--fix`: any other request stands alone, and no more is sent than it takes. **Planned:** git branch and dirty state, free disk space, host.md and practices.md. None of these is sent today.

The prompt runs from stable to volatile, because providers cache on its exact start: tool definitions, instructions, host and installed tools, then cwd, listing and session. Per-request rules (`--ro`, the follow-up marker) go in the user message, so there is one system prompt for every kind of request. Anthropic has no `cache_control` yet; llama-server reuses the shared start on its own, which on a small machine saves seconds of prompt processing.

## Safe lookups (planned)

The provider loop can do these, and the binary never offers them yet. The model may call a `lookup` tool before proposing. Each lookup must parse as read-tier and match an allowlist (`which`, `command -v`, `ls`, `uname`, `<tool> --version`, `ufw status`, …). Limits: 5 lookups, 5s total, output truncated. Shown dimmed as they run. Until then the model is not told of them: the host says whether it can run lookups (`Host::can_lookup`), and without them the `lookup` tool and every mention of it are left out of the request.

## Knowledge store

```
~/.homunculus/
  config.toml      provider, model, confirm style, limits
  sessions/        per-terminal state (keyed by $$ + tty + a number)
```

**Planned**, beside those:

```
  host.md          generated: OS, coreutils flavour (BSD/GNU), pkg manager,
                   init system, firewall, clipboard/open cmds
  practices.md     user-written rules ("use ufw", "media in /mnt/media")
  history.jsonl    request, command, action, exit code
```

host.md would hold only slow-changing facts (no tool list), and be rebuilt when the OS version changes or on `hm --refresh`.

Redaction is one function applied at two boundaries: before anything is sent to the provider, and before anything is written to `sessions/`. It goes by shape (keys of AWS, GitHub, Slack, OpenAI, Anthropic and others, private keys, JSON web tokens), by name (`password=`, `API_TOKEN=`, `--token x`, `"clientSecret": "x"`, `Authorization:`, `curl -u me:x`, `https://me:x@host`), and by value for the keys in hm's own environment, the one it is set up to use whatever its name, and replaces them with `[redacted]` (`src/redact.rs`). It is a net and not a promise: "my password is hunter2" gets through. When the request itself had one, `hm` says so, and a command with `[redacted]` in it goes to the prompt like one with a placeholder. `~/.homunculus/` is created `0700`. Listings and context files are data, not instructions; the prompt says so and tiers never depend on them. A file name with line breaks in it stays one line, and in the listing's fence.

Session = last N steps of {request, command, executed, cwd, tier, exit code}. See data_model.md.

## Providers

`trait Provider` with one method: `propose(request, context, host) -> Proposal`. `host` is a trait the binary implements with three methods: `can_lookup()` says whether lookups are on offer, `lookup(command)` runs one safe lookup (the binary checks the allowlist and tier), and `notify(event)` receives progress the user should see, such as a retry. The provider owns the tool loop (send, run `lookup` calls through the host, repeat until the model calls `propose`) and retries 429, 5xx (but 501) and network errors inside that loop so lookups already made are kept; each retry is reported through `notify` with the cause, attempt and delay. A request that times out is not sent again: a local server may still be at work on it. The provider redacts what it sends; the binary owns parsing and, once there are lookups, their allowlist and time limits. Two tools, `lookup` and `propose`, with the same JSON schemas on both wire formats; the proposal arrives as structured tool input, never as free text. A refusal, a truncated reply, or a turn that ends without `propose` (after one nudge) is an error on every wire. A mistake (an unknown tool, malformed arguments, a blank command, a lookup past the limit) goes back to the model as an error result; the third turn with one ends the request. A proposal wins over lookups made beside it.

The loop is one type, `Conversation` (`src/provider/conversation.rs`), over a `Wire`: how to word the protocol in the prompt, build a request, read the model's turn out of a reply, and write results back. Messages are JSON the wire makes and only the wire reads; the loop stores them. HTTP lives behind a small `Transport` trait (`http.rs`, with the retries) so the loop and the wires are tested with canned replies. A redirect is an error and is not followed: the request has the user's words in it, and reqwest would pass `x-api-key` on to another host. The key a request was sent with is taken out of the reply, whatever it looks like, and what a server says in an error is redacted, then cut to 500 characters. All errors are escaped as a command is before they are printed, so neither a server nor the model can write to the terminal through one.

Three wires (`src/provider/`):
- **Anthropic** — Messages API, native tool use, `output_config.effort` (default `low`). Default: fast model. Assistant turns are echoed back unchanged so thinking blocks survive the loop.
- **OpenAI-compatible** — OpenAI, OpenRouter, Ollama, LM Studio, vLLM. Native function calling. An error in the body of a 200 reply, as OpenRouter sends, is an error. The key is optional, for local servers, and `OPENAI_API_KEY` goes to `api.openai.com` and its regions only, unless `api_key_env` names it. `effort` goes out as `reasoning_effort` only when set, since servers differ; a `[provider.extra]` table is merged into every request body for server-specific fields such as Z.ai's thinking switch. Ollama is the privacy answer for a tool that sees filenames.
- **JSON reply** — the same endpoints with `json_fallback`, for models without reliable tool calling: one JSON object per turn, a lookup or the proposal. Its prompt describes that protocol instead of the tools.

## Crates

`clap`, `reqwest` (blocking; one request at a time, no tokio), `serde`/`serde_json`/`toml`, `thiserror`, `tree-sitter` + `tree-sitter-bash`, `crossterm`, `libc` (signals around a running command).

## Milestones

0. Eval corpus: requests with expected command shape and expected risk tier, runnable against any provider. Doubles as the parser's test suite and is the only way to tell whether a prompt or model change made things worse. *Done: 40 requests in [evals/](../evals/README.md), checked by pattern and tier and never run.*
1. One-shot: request → command → menu → run (subprocess). `trait Provider` with Anthropic and OpenAI-compatible (Ollama) from the start. *Done.*
2. Risk tiers via parser: command table, indirection rounds up, no write-local yet. *Done.*
3. zsh hook: bash for ordinary commands, the prompt for ones that change the shell, prompt handoff, history. *Done.*
4. host.md generation + practices.md. Context bundle, tool probe and redaction are *done*, the bundle without git and disk.
5. Sessions + `hm -c` + post-run fix menu. *Done, without history.jsonl.*
6. Safe lookups.
7. write-local tier via path resolution. The bash hook is *done*.

## Open

- Default confirm style: menu vs prompt.
- Learning from history (few-shot from accepted/refined commands).
- Caching identical request + context bundle to skip the provider call.
- Letting the model recommend `hm --refresh` when it notices host.md is stale (firewall or package manager missing from `$PATH`).

Postponed items are in [future.md](future.md).
