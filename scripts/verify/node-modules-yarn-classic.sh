#!/usr/bin/env bash
# Tries the way of Yarn 1 in the rule `node-modules`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/node-lib.sh"

RULE=node-modules
CACHE=("$APP/node_modules")

# The machine has it from Yarn's own installer.
YARN=$(version_in "$(yarn --version)")
[[ $YARN == 1.* ]] || fail "this is Yarn $YARN"
begin_way "Yarn $YARN" yarn.lock .yarn-integrity
STORE=$(yarn cache dir)

say "make a project with two packages"
make_project "$APP"
cd "$APP"
yarn install
works
keep_in_git node_modules/
copy_to "$BESIDE"

is_removed_and_made_again promises_enough

is_held_by_git
is_held_without yarn.lock
# Once it has begun, Yarn is `node` that runs `yarn.js`.
held_in_while "$APP" project_in_use node yarn run hold
held_in_while "$APP" project_in_use yarn yarn_script_waits
held_in_while "$APP" in_use tsc until_released "$APP/node_modules/.bin/tsc" --watch --noEmit --allowJs index.js
offered_while_beside node yarn run hold

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use node yarn run hold

runs_nothing_of_the_repository

# Yarn removes the mark of npm.
say "a project that npm installed before, with its lockfile still there"
make_project "$CODE/switched"
cd "$CODE/switched"
npm install
yarn install
shows offered "$PWD/node_modules"
[ -e package-lock.json ] && [ ! -e node_modules/.package-lock.json ] ||
  fail "the lockfile of npm is gone, or its mark is still there"
comes_back "$PWD"
works_in "$PWD"

passed "$RULE yarn.lock .yarn-integrity"
