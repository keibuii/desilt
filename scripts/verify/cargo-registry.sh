#!/usr/bin/env bash
# Tries the rule `cargo-registry`, for good and by way of the Trash.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects.sh"

CACHE=("$HOME/.cargo/registry/cache" "$HOME/.cargo/registry/src")
AROUND=("$HOME/.cargo" "$APP")

# The folder of the cache that an entry of the Trash came from: both have one of the same name.
came_from() {
  if [ -n "$(find "$1" -maxdepth 1 -name '*.crate')" ]; then
    echo "$HOME/.cargo/registry/cache"
  else
    echo "$HOME/.cargo/registry/src"
  fi
}

put_back() {
  local entry name
  name=$(basename "$(compgen -G "$HOME/.cargo/registry/index/*")")
  for entry in "$HOME/.Trash/$name"*; do
    mv -v "$entry" "$(came_from "$entry")/$name"
  done
}

begin "Cargo $(version_in "$(cargo --version)")" cargo-registry
make_cargo_project
rustup component add rust-analyzer

is_offered cargo-registry
held_while cargo-registry cargo cargo_tests
held_while cargo-registry rust-analyzer until_released rust-analyzer

clean_all cargo-registry
is_emptied

cargo_project_works_after_it

say "the same into the Trash, and back"
ls -A "$HOME/.Trash"
cache > "$WORK/cache.before"
"$DESILT" clean --only cargo-registry --yes
is_emptied
ls -A "$HOME/.Trash"
put_back
cache > "$WORK/cache.after"
same "$WORK/cache.before" "$WORK/cache.after" "what was put back"
rm -r target
cargo_project_builds --offline

passed cargo-registry
