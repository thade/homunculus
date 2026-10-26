# homunculus

`hm` turns a plain-English request into a shell command, shows it to you, and runs it when you press Enter.

```
$ hm "find all videos in this folder"
  find . -type f \( -iname '*.mkv' -o -iname '*.avi' -o -iname '*.mov' \)
  ✓ read-only
  [⏎] run  [r] refine  [?] explain  [c] copy  [Tab] to prompt  [q] quit
```

Follow up on the last command with `hm -c`:

```
$ hm -c "convert them all to mp4"
```

If a command fails, `hm --fix` retries it.

## Status

Early. `hm "<request>"` asks a real model, shows the menu, and runs the command as a subprocess on `y`; refine, explain, copy and quit work. No risk tiers yet, so every command shows as unknown risk and needs `y`. No shell hook or sessions yet. See [docs/design.md](docs/design.md).

## How it works

- An LLM proposes the command. You always see it before it runs.
- Commands are parsed, not trusted. Anything that writes, deletes, or needs `sudo` asks for more than a keypress. The model can add warnings but cannot lower the risk level.
- Only tools installed on your machine are used. If none fit, `hm` offers the install command instead.
- With the shell hook (`eval "$(hm --init zsh)"`), commands run in your shell, so `cd` works and the command lands in your history.
- `~/.homunculus/` holds a generated description of your machine and your own rules, like "use ufw" or "media lives in /mnt/media".

## Providers

Anthropic, or anything with an OpenAI-compatible API, including Ollama for local models. Example configs for each are in [examples/](examples/); point `HM_CONFIG` at one to try it.

## Planned CLI

```
hm "<request>"        propose a command
hm -c "<request>"     follow-up on the last command
hm --fix              retry the last failed command
hm -n "<request>"     print the command only
hm --ro "<request>"   read-only commands only
hm --init <shell>     print the shell hook (zsh, bash)
```
