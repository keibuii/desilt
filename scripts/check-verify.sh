#!/usr/bin/env bash
# Fails when a script in scripts/verify could remove something on somebody's own Mac. Each has
# to source lib.sh before it does anything else, and lib.sh has to refuse such a machine first.
# The `|| exit 1` counts: zsh has no BASH_SOURCE, and goes on after a `source` that failed when
# the script itself was sourced with `||` or `&&` behind it.
set -euo pipefail

cd "$(dirname "$0")/.."

# The first `count` lines of code of a file.
code() {
  awk -v count="$1" '!/^[[:space:]]*(#|$)/ && n++ < count' "$2"
}

fail() {
  echo "$1" >&2
  exit 1
}

# shellcheck disable=SC2016 # Compared as they are written.
start='set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1'
# shellcheck disable=SC2016
guard='if [ "${GITHUB_ACTIONS:-}" != true ] || [ "${RUNNER_ENVIRONMENT:-}" != github-hosted ]; then'

for script in scripts/verify/*.sh; do
  [ "$script" != scripts/verify/lib.sh ] || continue
  [ "$(code 2 "$script")" = "$start" ] || fail "$script does not begin by sourcing lib.sh"
done

[ "$(code 1 scripts/verify/lib.sh)" = "$guard" ] || fail "lib.sh does not begin with its guard"
for given in "" GITHUB_ACTIONS=true RUNNER_ENVIRONMENT=github-hosted; do
  code=0
  # shellcheck disable=SC2086 # Nothing at all when it is empty.
  said=$(env -u GITHUB_ACTIONS -u RUNNER_ENVIRONMENT $given bash scripts/verify/lib.sh 2>&1) ||
    code=$?
  [ "$code" = 1 ] && [ "$(wc -l <<< "$said")" -eq 1 ] || fail "lib.sh does not refuse to run"
done
