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

## Context and lookups

- Restrict lookups to `command -v` and `<tool> --version`; no path arguments. `ufw status` needs root.
- `git status` lazy or cached; it is seconds on a monorepo or NFS.
- Config switches: `history = false`, `context.ls = false`.
- BSD-vs-GNU cheat block in host.md on macOS (`sed -i ''`, no `-printf`, no `date -d`, no `grep -P`); flavour-tag the eval corpus.

## Open from design.md

- Default confirm style: menu vs prompt. With `confirm = "prompt"`, write-wide and privileged proposals still need to show the badge and ask before handing to the line editor.
- Few-shot from history, accepted steps only.
- Caching identical request + context bundle.
- Model recommends `init --refresh` when host.md looks stale.
