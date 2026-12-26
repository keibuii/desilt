#!/usr/bin/env bash
# Tries the rule `pnpm-store`, which keeps what a project still uses.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

GONE=$WORK/gone
# Another cache of pnpm, which the plan does not name.
OTHER=$HOME/Library/Caches/pnpm

# make <folder> <package>: a project with one dependency.
make() {
  mkdir -p "$1"
  cd "$1"
  npm init --yes > /dev/null
  pnpm add "$2"
}

# The copy that the store has of a file. Its name there is the SHA-512 of what it holds.
stored() {
  local sum
  sum=$(shasum -a 512 "$1" | cut -d ' ' -f 1)
  find "${CACHE[@]}" -type f -path "*/${sum:0:2}/${sum:2}*"
}

# A project that is new takes a package from the store without a network.
new_project_installs_offline() {
  local folder=$WORK/$1
  mkdir "$folder"
  cd "$folder"
  npm init --yes > /dev/null
  offline pnpm add --offline lodash
}

works() {
  "$@" node -e 'console.log(require("lodash").camelCase("it works"))'
}

npm install --global pnpm@12
begin "pnpm $(version_in "$(pnpm --version)")" pnpm-store
CACHE=("$(pnpm store path)")
AROUND=("$HOME/Library/pnpm" "$HOME/Library/Preferences/pnpm" "$APP")
echo "the store: ${CACHE[*]}"
mkdir -p "$HOME/Library/Preferences/pnpm"
echo 'fetch-retries=3' > "$HOME/Library/Preferences/pnpm/rc"

say "make two projects, and remove one"
make "$GONE" typescript@5.9.3
make "$APP" lodash
kept=$(stored "$APP/node_modules/lodash/lodash.js")
unused=$(stored "$GONE/node_modules/typescript/lib/typescript.js")
[ -n "$kept" ] && [ -n "$unused" ] || fail "the store does not have both packages"
rm -r "$GONE"
new_project_installs_offline before

is_offered pnpm-store
held_while pnpm-store pnpm pnpm exec "$HOLD"
held_while pnpm-store pn pn exec "$HOLD"
held_while pnpm-store pnpx pnpx --package semver --shell-mode "$HOLD"
held_while pnpm-store pnx pnx --package semver --shell-mode "$HOLD"

fingerprint "$OTHER" > "$WORK/other.before"
clean_a_part pnpm-store
fingerprint "$OTHER" > "$WORK/other.after"
[ ! -e "$unused" ] || fail "the package of the removed project is still there"
[ -e "$kept" ] || fail "the package of the other project is gone"

say "the other project after it"
cd "$APP"
works offline
rm -r node_modules
offline pnpm install --offline --frozen-lockfile
works offline
make "$GONE" typescript@5.9.3
[ "$(node -p 'require("typescript").version')" = 5.9.3 ] || fail "the removed package does not work"

# Last, so that a change here hides nothing of the above.
say "what the plan does not name"
new_project_installs_offline after || echo "a new project cannot be installed offline any more"
same "$WORK/other.before" "$WORK/other.after" "$OTHER"

passed pnpm-store
