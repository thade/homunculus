#!/bin/sh
# Dev runner: hm from source with examples/llamacpp-jetson.toml (llama-server on jetson:8080).
# No key. Runs in the current directory, which hm uses as context.
root=$(cd "$(dirname "$0")" && pwd)
HM_CONFIG="$root/examples/llamacpp-jetson.toml" exec cargo run -q --manifest-path "$root/Cargo.toml" --bin hm -- --time-to-input "$@"
