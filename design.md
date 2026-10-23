# homunculus (`hm`) — design

Natural language → shell command → one-keypress confirm. Rust, macOS + Linux.

What sets it apart from `gh copilot suggest`, Warp AI, `ai-shell` and the like: risk tiers
decided by a parser rather than the model, execution in the parent shell so `cd` and
history work, and a per-host knowledge store. Scope decisions should favour those three.

## Flow

```
request ─▶ context (host.md, practices.md, session) ─▶ model
        ◀─ safe lookups (optional, ≤5) ─┘
        ─▶ proposed command ─▶ availability + risk check ─▶ menu ─▶ run / prompt / refine
        ─▶ on failure: post-run menu (fix / prompt / dismiss)
```

## CLI

```
hm "<request>"        propose a command, show menu
hm c "<request>"      follow-up; previous command + output in context
hm fix                retry last failed command with its stderr
hm -n "<request>"     print command only (non-tty / scripting)
hm --ro "<request>"   cap at read-only tier
hm init <zsh|bash>    print shell hook
hm init --refresh     regenerate host.md
```

## Menu

```
$ hm "find all videos in this folder"
  find . -type f \( -iname '*.mkv' -o -iname '*.avi' -o -iname '*.mov' \)
  ✓ read-only
  [⏎] run  [r] refine  [?] explain  [c] copy  [Tab] to prompt  [q] quit
./holiday.mkv
./talks/keynote 2024.mov
… (14 files)

$ hm c "convert them all to mp4"
  find . -type f \( -iname '*.mkv' -o -iname '*.avi' -o -iname '*.mov' \) -print0 |
    while IFS= read -r -d '' f; do ffmpeg -n -i "$f" "${f%.*}.mp4" </dev/null; done
  ⚠ writes 14 new files under ./
  [⏎] run  [r] refine  [?] explain  [p] preview  [c] copy  [Tab] to prompt  [q] quit
```

Follow-ups build on the previous *command* when it was read-tier: "them" means "re-run that find and act on each result". This handles spaces in names and files that changed since. If the previous command wrote anything (a rename, a conversion), it is never re-run; the follow-up builds on captured output, or on the read-only prefix of the pipeline before the first write. Captured output is otherwise context only (counts, sanity checks).

Loops over files always redirect stdin (`</dev/null`) so tools like ffmpeg cannot consume the list. This is a rule in the prompt, not left to the model.

Menu skipped when: command has unfilled placeholders (goes to prompt, cursor on gap), not a tty (print only), or config says `confirm = "prompt"`.

## Shell integration

`eval "$(hm init zsh)"` defines an `hm` function. The binary draws UI on `/dev/tty` and returns `{action, cmd}` on fd 3; the function acts in the parent shell so `cd`/`export` persist and the command lands in history.

| action   | behaviour                                          | used for                          |
|----------|----------------------------------------------------|-----------------------------------|
| `run`    | `eval` in parent shell; stdout untouched, stderr tee'd to session log | default                 |
| `capture`| `eval` under a pty (`script -q`), full output to session log | commands whose output a follow-up needs; chosen by the model, never for tty programs |
| `prompt` | `print -z` / bash `READLINE_LINE`                   | Tab, placeholders                 |

stdout is not piped by default: once stdout is a pipe, `ls` drops columns and colour, `git` stops paging, and users blame `hm`. The exit code plus stderr is enough for `hm fix`. Editing happens in the shell's own line editor via `prompt`; there is no in-binary editor.

After `run`/`capture`, the function calls `hm` again with the exit code; non-zero shows the post-run menu.

Without the hook: binary runs commands as a subprocess, Tab copies to clipboard, warns on shell-state commands.

## Program availability

Proposals only use programs present on the machine. Nothing is stored: availability is checked against `$PATH` on the fly.

- On every run the binary probes a fixed list of ~30 common tools (ffmpeg, jq, rg, fd, docker, python3, node, gh, …) with a `$PATH` lookup and puts the hits in the context bundle. A few milliseconds, never stale, no round trip. The model may assume POSIX/coreutils basics on top of that.
- For the long tail the model may check candidates with one `command -v ffmpeg HandBrakeCLI …` lookup before choosing. This is the exception, not the normal path.
- Every command name in the parsed proposal is resolved on `$PATH`, shell builtins, and the user's aliases and functions before the menu is shown. A miss goes back to the model once to regenerate.
- The hook passes alias definitions and function names on each call (zsh `${(kv)aliases}` / `${(k)functions}`, bash `alias -p` / `compgen -A function`). They stay in the binary for resolution and expansion; the model never sees them unless practices.md names one. The model prefers real programs. Without the hook, only `$PATH` and builtins count.
- Aliases are expanded before risk tiering. Only the first word of a simple command is expanded, recursively with a depth cap. A command that uses a zsh global alias (`alias -g`) is opaque. Functions, and aliases that resolve to one, are opaque and round up to write-wide.
- If nothing installed can do the job, `hm` says so and offers the install command (`brew install ffmpeg`, `apt install ffmpeg`) as its own proposal.

## Risk tiers

Parsed with tree-sitter-bash, not judged by the model. Model may add warnings but never lowers a tier. Unknown commands round up.

The parser alone sees command names; destructiveness often hides in flags, arguments and indirection. Rules:

- A per-command table of destructive flags and args: `find -delete` / `-exec`, `sed -i`, `rsync --delete`, `git push --force`, `git clean`, `chmod -R`, `>` / `>|` redirections, `tee`.
- Indirection is opaque and rounds up to write-wide at least: `xargs`, `find -exec`, `bash -c`, `sh -c`, `eval`, `ssh host cmd`, `python -c`, `sudo -u`, `env`, `nohup`.
- Unknown commands and unresolvable paths default to write-wide, never read.
- write-local requires every written path to resolve under cwd after expansion; if any argument cannot be resolved statically, round up. Path resolution is a later milestone; until then there is no write-local tier.

| tier         | examples                                   | confirm      |
|--------------|--------------------------------------------|--------------|
| read         | `find`, `ls`, `ffprobe`, `ufw status`      | ⏎            |
| write-local  | writes under cwd                           | ⏎ + ⚠        |
| write-wide   | `rm -r`, writes outside cwd, `chmod -R`    | `y`          |
| privileged   | `sudo`, `dd`, `mkfs`, firewall, `curl \| sh` | type `yes`   |

## Context bundle

Every request sends a cheap, fixed bundle up front so the common cases need no lookups: cwd, a truncated `ls` of cwd, git branch and dirty state, free disk on cwd's filesystem, host.md, practices.md, and the session. Lookups are for the unusual cases.

## Safe lookups

Model may call a `lookup` tool before proposing. Each lookup must parse as read-tier and match an allowlist (`which`, `command -v`, `ls`, `uname`, `<tool> --version`, `ufw status`, …). Limits: 5 lookups, 5s total, output truncated. Shown dimmed as they run.

## Knowledge store

```
~/.homunculus/
  config.toml      provider, model, confirm style, limits
  host.md          generated: OS, coreutils flavour (BSD/GNU), pkg manager,
                   init system, firewall, clipboard/open cmds
  practices.md     user-written rules ("use ufw", "media in /mnt/media")
  sessions/        per-terminal state (keyed by $HM_SESSION)
  history.jsonl    request, command, action, exit code
```

host.md holds only slow-changing facts (no tool list), so it is rebuilt when the OS version changes or on `init --refresh`.

Redaction runs on everything sent to the provider: captured output, `ls` listings, and context files are scanned for key-shaped strings (AWS, GitHub, Slack tokens, `-----BEGIN`, `password=`) and `.env`-style assignments, which are replaced with `[redacted]`. Captured output from untrusted commands is data, not instructions; the prompt says so and tiers never depend on it.

Session = last N steps of {request, command, exit code, truncated output}. For `hm c`, the previous command is the primary input; output is supporting context.

## Providers

`trait Provider` with two impls:
- **Anthropic** — Messages API, native tool use. Default: fast model.
- **OpenAI-compatible** — OpenAI, OpenRouter, Ollama, LM Studio, vLLM. Falls back to a JSON reply protocol for models without reliable tool calling. Ollama is the privacy answer for a tool that sees filenames and command output, so this lands early rather than last.

## Crates

`clap`, `tokio`, `reqwest`, `serde`/`toml`, `tree-sitter` + `tree-sitter-bash`, `crossterm`.

## Milestones

0. Eval corpus: requests with expected command shape and expected risk tier, runnable against any provider. Doubles as the parser's test suite and is the only way to tell whether a prompt or model change made things worse.
1. One-shot: request → command → menu → run (subprocess). `trait Provider` with Anthropic and OpenAI-compatible (Ollama) from the start.
2. Risk tiers via parser: command table, indirection rounds up, no write-local yet.
3. zsh hook: run in parent shell, prompt handoff, history, stderr capture.
4. host.md generation + practices.md + context bundle + tool probe + redaction.
5. Sessions + `hm c` + post-run fix menu + pty capture.
6. Safe lookups.
7. write-local tier via path resolution, bash hook.

## Open

- Default confirm style: menu vs prompt.
- Learning from history (few-shot from accepted/refined commands).
- How the model signals "this command needs `capture`" without being able to lower a tier.
- Caching identical request + context bundle to skip the provider call.
- Letting the model recommend `init --refresh` when it notices host.md is stale (firewall or package manager missing from `$PATH`).
