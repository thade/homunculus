#!/bin/sh
# Dev runner: hm from source with examples/zai.toml (Z.ai, glm-5.3-flash).
# Key from ZAI_API_KEY. Runs in the current directory, which hm uses as context.
root=$(cd "$(dirname "$0")" && pwd)
HM_CONFIG="$root/examples/zai.toml" exec cargo run -q --manifest-path "$root/Cargo.toml" --bin hm -- --time-to-input "$@"
