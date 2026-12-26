# Future

Postponed on purpose. Most of it is a table row, a prompt rule, or a small feature that can land on its own.

## Program availability

- Resolve every command name in the proposal on `$PATH`, shell builtins, and the user's aliases and functions before the menu is shown. A miss goes back to the model once to regenerate.
- The hook passes alias definitions and function names on each call (zsh `${(kv)aliases}` / `${(k)functions}`, bash `alias -p` / `compgen -A function`). They stay in the binary for resolution and expansion; the model never sees them unless practices.md names one. Without the hook, only `$PATH` and builtins count.
- Expand aliases before the risk rating. It matters only for a command entered at the prompt (`cd x && ls`), since bash does not see them. Only the first word of a simple command is expanded, recursively with a depth cap. A command that uses a zsh global alias (`alias -g`) is opaque. Functions, and aliases that resolve to one, round up to write-wide.
- For the long tail the model may check candidates with one `command -v ffmpeg HandBrakeCLI …` lookup before choosing.
- If nothing installed can do the job, say so and offer the install command (`brew install ffmpeg`, `apt install ffmpeg`) as a proposal of its own.

## Risk tier table contents

- zsh global and suffix aliases (`$galiases`, `$saliases`) passed by the hook so the "global alias is opaque" rule can fire.
- Alias and function lists streamed over stdin and cached by hash; oh-my-zsh lists approach `ARG_MAX` as argv.
- write-local via symlinks: `realpath` the parent directory at tier time.
- Track the rate of `y` confirmations from history as a sign the badge has become noise.

## Follow-ups

- Prompt rule: time- and order-relative selectors (`-mmin -30`, `ls -t | head`, `ps | grep`) are not re-run; freeze the list instead.
- Prompt rule: destructive follow-ups verify the product exists per file (`[ -f "${f%.*}.mp4" ] && rm -- "$f"`).
- Output capture, in-binary with a pty crate, for follow-ups that need the previous output. Not `script -q`.

## Shell integration

- `[p] preview` in the menu: a dry run is a per-program table (`rsync -n`, `rm` → `ls`).
- fish. The hook evals bash syntax in the user's shell, and fish cannot (`for … do … done`, `$(…)`, `${f%.*}`, `2>&1`). Running through `bash -c` loses `cd`, `export` and history; asking the model for fish syntax defeats the bash parser. Dropped until there is a plan.

- history.jsonl: nothing reads it yet, and it keeps what the user asked forever.

## Providers

- 429 is ambiguous: Z.ai returns it for "insufficient balance" with error code 1113, which no retry will fix. Retry 429 only when `Retry-After` is present, or stop retrying when the body is identical twice.
- Named provider profiles in config.toml with `-p <name>` and `-m <model>` overrides, so the eval corpus can run against each.
- Z.ai: the general endpoint `api.z.ai/api/paas/v4` and the Coding Plan endpoint `api.z.ai/api/coding/paas/v4` are separate pools with separate billing. glm-5.3-flash takes 6–30s per request against Haiku's 2s.

## Context and lookups

- Restrict lookups to `command -v` and `<tool> --version`; no path arguments. `ufw status` needs root.
- `git status` lazy or cached; it is seconds on a monorepo or NFS.
- Config switches: `history = false`, `context.ls = false`.
- BSD-vs-GNU cheat block in host.md on macOS (`sed -i ''`, no `-printf`, no `date -d`, no `grep -P`); the eval corpus (`evals/`) already checks for the GNU flags that fail there.

## Open from design.md

- Default confirm style: menu vs prompt. With `confirm = "prompt"`, write-wide and privileged proposals still need to show the badge and ask before handing to the line editor.
- Few-shot from history, accepted steps only.
- Caching identical request + context bundle.
- Model recommends `hm --refresh` when host.md looks stale.
