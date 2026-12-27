#!/usr/bin/env bash
# Tries the way of Yarn 2 and later in the rule `node-modules`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/node-lib.sh"

RULE=node-modules
CACHE=("$APP/node_modules")
STORE=$HOME/.yarn/berry/cache

# Without this setting Yarn makes no `node_modules` at all. The project also names its own Yarn,
# which the one of the machine then runs.
say "make a project with two packages"
make_project "$APP"
cd "$APP"
echo 'nodeLinker: node-modules' > .yarnrc.yml
yarn set version stable
cat .yarnrc.yml
YARN=$(version_in "$(yarn --version)")
[[ $YARN != 1.* ]] || fail "this is Yarn $YARN"
begin_way "Yarn $YARN" yarn.lock .yarn-state.yml
cd "$APP"
yarn install
works
keep_in_git node_modules/ .yarn/install-state.gz
copy_to "$BESIDE"

is_removed_and_made_again promises_enough

is_held_by_git
is_held_without yarn.lock
held_in_while "$APP" project_in_use node yarn run hold
held_in_while "$APP" in_use tsc until_released "$APP/node_modules/.bin/tsc" --watch --noEmit --allowJs index.js
offered_while_beside node yarn run hold

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use node yarn run hold

runs_nothing_of_the_repository

passed "$RULE yarn.lock .yarn-state.yml"
