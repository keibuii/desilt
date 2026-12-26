#!/usr/bin/env bash
# Tries the rule `cargo-git`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects.sh"

CACHE=("$HOME/.cargo/git/db" "$HOME/.cargo/git/checkouts")
AROUND=("$HOME/.cargo" "$APP")

begin "Cargo $(version_in "$(cargo --version)")" cargo-git
make_cargo_project
rustup component add rust-analyzer

is_offered cargo-git
held_while cargo-git cargo cargo_tests
held_while cargo-git rust-analyzer until_released rust-analyzer

clean_all cargo-git
is_emptied

cargo_project_works_after_it

passed cargo-git
