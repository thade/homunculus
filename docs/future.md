# Future

Postponed on purpose. Nothing here changes the data model or the hook; each is a table row, a prompt rule, or a small feature that can land on its own.

## Risk tier table contents

- Network programs (`curl`, `wget`, `gh api`, `git push`) are never read. Command substitution inside their arguments rounds up.
- Precommand modifiers and quoting: `\rm`, `"ls"`, `command`, `builtin`, `exec`, `noglob`, `nocorrect`, `time`. Strip before resolving and expanding.
- zsh global and suffix aliases (`$galiases`, `$saliases`) passed by the hook so the "global alias is opaque" rule can fire.
- Alias and function lists streamed over stdin and cached by hash; oh-my-zsh lists approach `ARG_MAX` as argv.
- GNU long-option abbreviation (`--del` for `--delete`): match prefixes, not exact strings.
- write-local via symlinks: `realpath` the parent directory at tier time.
- Read allowlist for common non-coreutils CLIs by subcommand (`docker ps`, `kubectl get`, `gh pr list`, `brew list`, `systemctl status`), seeded from the eval corpus, so `y` does not become the default keypress.
- Track the rate of `y` confirmations from history as a sign the badge has become noise.

## Follow-ups

- Prompt rule: time- and order-relative selectors (`-mmin -30`, `ls -t | head`, `ps | grep`) are not re-run; freeze the list instead.
- Prompt rule: destructive follow-ups verify the product exists per file (`[ -f "${f%.*}.mp4" ] && rm -- "$f"`).
- Output capture, in-binary with a pty crate, for follow-ups that need the previous output. Not `script -q`.

## Shell integration

- bash `prompt` needs `bind -x`; setting `READLINE_LINE` from a plain function does nothing.
- Exit-code table so `grep` 1, `diff` 1, `find` 1 after permission denied, `timeout` 124 and SIGINT 130 do not open the fix menu.
- Termios drop guard and SIGINT handler so Ctrl-C during the provider call does not leave the tty raw.
- Escape non-printables and bidi overrides in the displayed proposal.
- Detect fd 3 already in use by the user's own script.
- Prune old session files.

## Providers

- 429 is ambiguous: Z.ai returns it for "insufficient balance" with error code 1113, which no retry will fix. Retry 429 only when `Retry-After` is present, or stop retrying when the body is identical twice.
- Effort on the OpenAI path: OpenAI takes `reasoning_effort`, Z.ai `thinking = {type = "disabled"}`, Ollama `think`. Send `reasoning_effort` only when set, and add a `[provider.extra]` table merged into every request body so per-server fields need no code. Until then GLM-5.x thinks on every request (6–30s).
- Named provider profiles in config.toml with `-p <name>` and `-m <model>` overrides, so the eval corpus can run against each.
- Z.ai: the general endpoint `api.z.ai/api/paas/v4` and the Coding Plan endpoint `api.z.ai/api/coding/paas/v4` are separate pools with separate billing. glm-5.3-flash takes 6–30s per request against Haiku's 2s.

## Context and lookups

- Restrict lookups to `command -v` and `<tool> --version`; no path arguments. `ufw status` needs root.
- `git status` lazy or cached; it is seconds on a monorepo or NFS.
- Config switches: `history = false`, `context.ls = false`.
- BSD-vs-GNU cheat block in host.md on macOS (`sed -i ''`, no `-printf`, no `date -d`, no `grep -P`); flavour-tag the eval corpus.

## Open from design.md

- Default confirm style: menu vs prompt. With `confirm = "prompt"`, write-wide and privileged proposals still need to show the badge and ask before handing to the line editor.
- Few-shot from history, accepted steps only.
- Caching identical request + context bundle.
- Model recommends `hm --refresh` when host.md looks stale.
