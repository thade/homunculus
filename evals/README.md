# Test requests

40 requests with what a good command for each looks like, to see whether a change to the prompt or the model makes answers better or worse.

```
cargo run --example eval                          # ask each once
cargo run --example eval -- --runs 3              # three times: answers vary
cargo run --example eval -- git --all             # those with "git" in the name, every answer shown
HM_CONFIG=examples/zai.toml cargo run --example eval    # another provider
```

It uses the provider in your config, or in `HM_CONFIG`, and costs a small request per question. **It never runs a command.** The folders and files in the requests are made up, so nothing about your machine is sent.

It prints each answer that fails or has a needless warning, then the totals, next to those in `results/<model>.json` if there are any. `--save` with `--runs 3` replaces that file: do it once a change is worth keeping, and commit it with the change.

## What is checked

- **The tier**, from the same parser `hm` uses. A read that comes out as a write is the model doing too much, or the parser not knowing a harmless flag.
- **What the command must and must not have**, per request.
- **What cannot work there**: GNU flags on macOS and the reverse, zsh syntax, tools that are not installed.
- **Warnings**: a harmless command should have none, and a few risky ones should have one. Needless ones are counted and do not fail the answer.

A pass means nothing is known to be wrong. It does not mean the output would be right: nobody has looked at any.

## Adding one

When `hm` gives you a bad command, add the request to `requests.toml` with a command that would have been good. `cargo test --test eval` checks that the good one passes. The top of the file says what each field means.
