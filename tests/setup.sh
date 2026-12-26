# Sourced by the terminal tests, which `set --` the tools they need first.
#
# No test may reach a real model. A request that gets as far as the provider
# goes to a port nobody listens on and fails at once, and it has no key to send
# even if that is changed.
HM_CONFIG=$(cd "$(dirname "$0")" && pwd)/offline.toml
export HM_CONFIG
unset $(env | sed -n 's/^\([A-Za-z0-9_]*_KEY\)=.*/\1/p')

# Without its tools a test is skipped; with HM_TEST_ALL set, as in CI, it fails.
for tool in "$@"; do
    command -v "$tool" >/dev/null 2>&1 && continue
    echo "$(basename "$0"): $tool not found, skipping"
    [ -z "$HM_TEST_ALL" ] || exit 1
    exit 0
done
