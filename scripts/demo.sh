#!/usr/bin/env bash
# Tries every command on a made-up home in target/demo, without touching a real cache.
# Besides the commands of the program: `reset` puts the made-up files back, and `check` says
# what is left. A debug build on purpose: it refuses to remove anything from your own home.
set -euo pipefail

# Settings for the real caches, which would change what the demo shows.
unset UV_LINK_MODE UV_CONFIG_FILE XDG_CONFIG_HOME XDG_CONFIG_DIRS GOCACHE
# Cargo itself removes downloads from ~/.cargo that were not used for months. Not from here.
export CARGO_CACHE_AUTO_CLEAN_FREQUENCY=never

exec cargo run --quiet --manifest-path "$(dirname "$0")/../Cargo.toml" \
  --package desilt --example demo -- "$@"
