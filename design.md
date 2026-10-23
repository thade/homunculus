# homunculus (`hm`) — design

Natural language → shell command → one-keypress confirm. Rust, macOS + Linux.

## Flow

```
request ─▶ context (host.md, practices.md, session) ─▶ model
        ◀─ safe lookups (optional, ≤5) ─┘
        ─▶ proposed command ─▶ availability + risk check ─▶ menu ─▶ run / prompt / refine
        ─▶ on failure: post-run menu (fix / edit / dismiss)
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
  [⏎] run  [e] edit  [r] refine  [?] explain  [Tab] to prompt  [q] quit
./holiday.mkv
./talks/keynote 2024.mov
… (14 files)

$ hm c "convert them all to mp4"
  find . -type f \( -iname '*.mkv' -o -iname '*.avi' -o -iname '*.mov' \) -print0 |
    while IFS= read -r -d '' f; do ffmpeg -n -i "$f" "${f%.*}.mp4" </dev/null; done
  ⚠ writes 14 new files under ./
  [⏎] run  [e] edit  [r] refine  [?] explain  [p] preview  [Tab] to prompt  [q] quit
```

Follow-ups build on the previous *command*, not its output: "them" means "re-run that find and act on each result". This handles spaces in names and files that changed since. Captured output is context only (counts, sanity checks).

Menu skipped when: command has unfilled placeholders (goes to prompt, cursor on gap), not a tty (print only), or config says `confirm = "prompt"`.

## Shell integration

`eval "$(hm init zsh)"` defines an `hm` function. The binary draws UI on `/dev/tty` and returns `{action, cmd}` on fd 3; the function acts in the parent shell so `cd`/`export` persist and the command lands in history.

| action   | behaviour                                          | used for                          |
|----------|----------------------------------------------------|-----------------------------------|
| `run`    | `eval` in parent shell, output tee'd to session log | default                           |
| `raw`    | `eval`, no capture                                  | tty programs (vim, less, ssh, htop) — auto-detected |
| `prompt` | `print -z` / bash `READLINE_LINE`                   | Tab, placeholders                 |

After `run`/`raw`, the function calls `hm` again with the exit code; non-zero shows the post-run menu.

Without the hook: binary runs commands as a subprocess, Tab copies to clipboard, warns on shell-state commands.

## Program availability

Proposals only use programs present on the machine. host.md lists installed tools so the model picks from them up front; every command name in the parsed proposal is then checked on `$PATH` (plus shell builtins/functions) before the menu is shown. A missing program goes back to the model to regenerate with what's available. If nothing installed can do the job, `hm` says so and offers the install command (`brew install ffmpeg`, `apt install ffmpeg`) as its own proposal.

## Risk tiers

Parsed with tree-sitter-bash, not judged by the model. Model may add warnings but never lowers a tier. Unknown commands round up.

| tier         | examples                                   | confirm      |
|--------------|--------------------------------------------|--------------|
| read         | `find`, `ls`, `ffprobe`, `ufw status`      | ⏎            |
| write-local  | writes under cwd                           | ⏎ + ⚠        |
| write-wide   | `rm -r`, writes outside cwd, `chmod -R`    | `y`          |
| privileged   | `sudo`, `dd`, `mkfs`, firewall, `curl \| sh` | type `yes`   |

## Safe lookups

Model may call a `lookup` tool before proposing. Each lookup must parse as read-tier and match an allowlist (`which`, `command -v`, `ls`, `uname`, `<tool> --version`, `ufw status`, …). Limits: 5 lookups, 5s total, output truncated. Shown dimmed as they run.

## Knowledge store

```
~/.homunculus/
  config.toml      provider, model, confirm style, limits
  host.md          generated: OS, coreutils flavour (BSD/GNU), pkg manager,
                   init system, firewall, clipboard/open cmds, notable tools
  practices.md     user-written rules ("use ufw", "media in /mnt/media")
  sessions/        per-terminal state (keyed by $HM_SESSION)
  history.jsonl    request, command, action, exit code
./.homunculus.md   optional per-directory context
```

Session = last N steps of {request, command, exit code, truncated output}. For `hm c`, the previous command is the primary input; output is supporting context.

## Providers

`trait Provider` with two impls:
- **Anthropic** — Messages API, native tool use. Default: fast model.
- **OpenAI-compatible** — OpenAI, OpenRouter, Ollama, LM Studio, vLLM. Falls back to a JSON reply protocol for models without reliable tool calling.

## Crates

`clap`, `tokio`, `reqwest`, `serde`/`toml`, `tree-sitter` + `tree-sitter-bash`, `crossterm`.

## Milestones

1. One-shot: request → command → menu → run (subprocess). Anthropic only.
2. zsh hook: run in parent shell, prompt handoff, history.
3. Risk tiers via parser.
4. host.md generation + practices.md.
5. Sessions + `hm c` + post-run fix menu.
6. Safe lookups.
7. OpenAI-compatible provider, bash hook.

## Open

- Default confirm style: menu vs prompt.
- Redaction of secrets in captured output before sending.
- Learning from history (few-shot from accepted/refined commands).
