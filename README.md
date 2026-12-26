# homunculus

`hm` turns a plain-English request into a shell command, shows it to you, and runs it when you say so.

![hm what is using port 3000: lsof -nP -iTCP:3000 -sTCP:LISTEN, rated read-only, runs on Enter. Then hm -c kill it: kill $(lsof -nP -iTCP:3000 -sTCP:LISTEN -t), rated write-wide because it stops processes, with a warning, runs on y.](docs/menu.svg)

`hm -c` follows up on the last command, so it knows what "it" is.

If a command fails, `hm` offers to fix it, then or later with `hm --fix`. It does not see what the command printed; tell it with `hm -c "it said …"` if that matters.

## Status

Early. It is used daily on macOS with zsh. The tests, which drive the menu and both shell hooks in a terminal, also pass on Linux (Ubuntu) and with bash, from the 3.2 that macOS comes with to 5.3, but nobody has used it there day to day yet.

## Install

You need [Rust](https://rustup.rs).

```
cargo install --locked --git https://github.com/thade/homunculus
```

Then load the shell hook, for zsh:

```
echo 'eval "$(hm --init zsh)"' >> ~/.zshrc
```

or for bash (on macOS the file is `~/.bash_profile`):

```
echo 'eval "$(hm --init bash)"' >> ~/.bashrc
```

Set `ANTHROPIC_API_KEY`, or see [Providers](#providers).

## What is sent

Every request sends the provider what you typed, the path of the current directory and the names of up to 60 files in it, your operating system, and which of some 40 common tools are installed. `-c` and `--fix` also send the last few requests and commands from that terminal, with their exit codes. If your request has the name of one of your aliases or functions in it, that name is marked as yours. What a command printed is never sent, nor what an alias stands for.

What looks like a password or a key is taken out first. That is a net and not a promise. For full privacy, use a [local model](#providers).

## How it works

- An LLM proposes the command. It never runs before you have seen all of it and pressed a key.
- `hm` parses the command and rates it itself. One that only reads runs on Enter, one that may change something needs `y`, and a dangerous one (`sudo`, deleting your home folder, running code from the network) needs `yes` typed out. What the parser does not know counts as a change. The model can add warnings but cannot lower the rating.
- The model is told which common tools you have. `hm` then checks that every program in the command is there. If one is not, it asks for another command, which may be one that installs it.
- With the shell hook, `cd` and `export` act on your shell, your aliases and functions can be used and are rated by what they run, Tab puts the command on your prompt to edit with the cursor at the first `<gap>` to fill in, and what ran lands in your history. Without it, commands run in a shell of their own and Tab copies.
- `~/.homunculus/sessions/` holds the last 10 commands of each terminal for `-c` and `--fix`. Those of closed terminals are removed. `session_steps = 0` turns this off.

**The rating is a safety net, not a guarantee.** It says what a command may do, and not whether that is what you wanted, and it can have mistakes. Read the command before you run it.

## Usage

```
hm <request>          propose a command
hm -c <request>       follow up on the last command
hm --fix              replace the last command, which failed
hm -n <request>       print the command only
hm --ro <request>     read-only commands only
hm --init <shell>     print the shell hook (zsh or bash)
hm --config           print the settings in use, without the API key
```

Options go before the request. Quote a request that has `'`, `*` or `?` in it, or anything else that means something to your shell; with the zsh hook, `*` and `?` are fine as they are.

## Providers

Anthropic, or anything with an OpenAI-compatible API, including Ollama for local models. Example configs for each are in [examples/](examples/): copy one to `~/.homunculus/config.toml`, or point `HM_CONFIG` at one to try it. `OPENAI_API_KEY` is sent to OpenAI only; for another server, name the variable that has its key with `api_key_env`.

## More

- [docs/design.md](docs/design.md): how it is built and why, with what is planned
- [docs/data_model.md](docs/data_model.md): settings and files
- [evals/](evals/README.md): the test requests for prompts and models

## Licence

[MIT](LICENSE)
