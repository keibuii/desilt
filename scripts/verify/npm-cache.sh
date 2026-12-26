#!/usr/bin/env bash
# Tries the rule `npm-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

CACHE=("$HOME/.npm/_cacache")
# What `npx` has installed lies beside the cache, in `_npx`.
AROUND=("$HOME/.npm" "$HOME/.npmrc" "$APP")

compiles() {
  "$@" node -e 'console.log(require("@swc/core").transformSync("let a = 1").code)'
}

begin "npm $(version_in "$(npm --version)")" npm-cache
say "make a project with one dependency"
echo 'fund=false' >> "$HOME/.npmrc"
mkdir -p "$APP"
cd "$APP"
npm init --yes > /dev/null
npm install @swc/core
npm pkg set scripts.hold="$HOLD"
npx --yes semver 1.2.3

is_offered npm-cache
held_while npm-cache npm npm run hold
held_while npm-cache npx npx --yes --package semver --call "$HOLD"

clean_all npm-cache
is_emptied

say "the project after it"
compiles offline
# What npx has installed is still there. To find it by its name npx asks the registry again.
offline "$(compgen -G "$HOME/.npm/_npx/*/node_modules/.bin/semver")" 1.2.3
npx --yes semver 1.2.3
npm ci
compiles env

passed npm-cache
