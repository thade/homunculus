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

Early. `hm "<request>"` asks a real model, shows the menu, and runs the command on `y`; refine, explain, copy and quit work, and so do the zsh hook and the risk tiers: Enter runs what only reads, a change needs `y`, and the dangerous ones a typed `yes`. No sessions yet, so `-c` and `--fix` do not work. See [docs/design.md](docs/design.md).

## Install

```
cargo install --path .
echo 'eval "$(hm --init zsh)"' >> ~/.zshrc
```

Set `ANTHROPIC_API_KEY`, or see [Providers](#providers). Every request sends the provider the names of the files in the current directory and which common tools are installed. What looks like a password or a key is taken out first, but that is a net and not a promise.

## How it works

- An LLM proposes the command. You always see it before it runs.
- Commands are parsed, not trusted. Anything that writes, deletes, or needs `sudo` asks for more than a keypress. The model can add warnings but cannot lower the risk level.
- Only tools installed on your machine are used. If none fit, `hm` offers the install command instead.
- With the shell hook (`eval "$(hm --init zsh)"`), `cd` and `export` act on your shell, Tab puts the command on your prompt to edit, and what ran lands in your history.
- `~/.homunculus/` holds a generated description of your machine and your own rules, like "use ufw" or "media lives in /mnt/media".

## Providers

Anthropic, or anything with an OpenAI-compatible API, including Ollama for local models. Example configs for each are in [examples/](examples/); point `HM_CONFIG` at one to try it. `hm --config` prints the settings in use, but never the API key.

## Planned CLI

```
hm "<request>"        propose a command
hm -c "<request>"     follow-up on the last command
hm --fix              retry the last failed command
hm -n "<request>"     print the command only
hm --ro "<request>"   read-only commands only
hm --init <shell>     print the shell hook (zsh, bash)
hm --config           print the settings in use, without the API key
```
