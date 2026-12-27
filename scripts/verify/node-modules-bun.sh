#!/usr/bin/env bash
# Tries the way of Bun in the rule `node-modules`, with the lockfile that is text.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/node-lib.sh"

RULE=node-modules
CACHE=("$APP/node_modules")
STORE=$HOME/.bun/install/cache

install_bun
begin_way "Bun $(version_in "$(bun --version)")" file=bun.lock

say "make a project with two packages"
make_project "$APP"
cd "$APP"
bun install
works
keep_in_git node_modules/
copy_to "$BESIDE"

# Bun clones each package from its store.
is_removed_and_made_again nothing

is_held_by_git
is_held_without bun.lock
held_in_while "$APP" project_in_use bun bun run hold
held_in_while "$APP" project_in_use bun.exe "$BUN_OF_NPM" run hold
held_in_while "$APP" project_in_use node program_waits
held_in_while "$APP" in_use tsc until_released "$APP/node_modules/.bin/tsc" --watch --noEmit --allowJs index.js
offered_while_beside bun bun run hold

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use bun bun run hold

runs_nothing_of_the_repository

# Here Bun keeps the packages in a folder of its own, `.bun/`.
say "a monorepo"
make_monorepo "$CODE/monorepo" "workspace:*"
cd "$CODE/monorepo"
npm pkg set --json 'workspaces=["apps/*", "packages/*"]'
bun install
only_the_top_goes "$CODE/monorepo"

# Bun has no mark of its own, so that of the tool before it still speaks against it.
npm install --global pnpm@12
is_held_after_a_switch pnpm pnpm-lock.yaml bun
shows record_of_another_tool "$PWD/node_modules"
removes_nothing "$PWD"

is_held_after_a_switch npm package-lock.json bun
shows record_of_another_tool "$PWD/node_modules"
removes_nothing "$PWD"
echo "installed from scratch:"
rm -r node_modules
bun install
comes_back "$PWD"
works_in "$PWD"

passed "$RULE bun.lock"
