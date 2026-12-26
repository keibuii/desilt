#!/usr/bin/env bash
# Tries every command on a made-up home in target/demo, without touching a real cache.
# Besides the commands of the program: `reset` puts the made-up files back, and `check` says
# what is left. A debug build on purpose: it refuses to remove anything from your own home.
set -euo pipefail

exec cargo run --quiet --manifest-path "$(dirname "$0")/../Cargo.toml" \
  --package desilt --example demo -- "$@"
