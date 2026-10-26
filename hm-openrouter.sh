#!/bin/sh
# Dev runner: hm from source with examples/openrouter.toml (OpenRouter, deepseek/deepseek-v4-flash).
# Key from OPENROUTER_API_KEY. Runs in the current directory, which hm uses as context.
root=$(cd "$(dirname "$0")" && pwd)
HM_CONFIG="$root/examples/openrouter.toml" exec cargo run -q --manifest-path "$root/Cargo.toml" --bin hm -- --time-to-input "$@"
