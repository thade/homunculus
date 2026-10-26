#!/bin/sh
# Dev runner: hm from source with examples/anthropic.toml (Anthropic, claude-haiku-5-5).
# Key from ANTHROPIC_API_KEY. Runs in the current directory, which hm uses as context.
root=$(cd "$(dirname "$0")" && pwd)
HM_CONFIG="$root/examples/anthropic.toml" exec cargo run -q --manifest-path "$root/Cargo.toml" --bin hm -- --time-to-input "$@"
