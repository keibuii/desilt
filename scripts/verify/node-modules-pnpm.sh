#!/usr/bin/env bash
# Tries the way of pnpm in the rule `node-modules`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/node-lib.sh"

RULE=node-modules
CACHE=("$APP/node_modules")

# pnpm puts its lockfile and its mark at the top of a workspace, and leaves those of npm in a
# package. Only the way of npm is unlocked here, so nothing but the lockfile above holds it.
is_held_in_a_workspace() {
  local top=$CODE/joined
  local package=$top/apps/shop
  say "a package of npm that becomes a part of a workspace of pnpm"
  make_project "$package"
  cd "$top"
  echo node_modules/ > .gitignore
  git init --quiet
  (cd "$package" && npm install)
  shows offered "$package/node_modules"
  echo '{ "name": "joined", "version": "1.0.0", "private": true }' > package.json
  printf '%s\n' packages: '  - apps/*' > pnpm-workspace.yaml
  pnpm install
  works_in "$package"
  tell_first_level "$top"
  tell_first_level "$top/node_modules"
  tell_first_level "$package"
  shows records_of_several_tools "$package/node_modules"
  removes_nothing "$top"
}

npm install --global pnpm@12
begin_way "pnpm $(version_in "$(pnpm --version)")" file=pnpm-lock.yaml mark=.modules.yaml
STORE=$(pnpm store path)

say "make a project with two packages"
make_project "$APP"
cd "$APP"
pnpm install
works
keep_in_git node_modules/
copy_to "$BESIDE"

# pnpm clones each file from its store.
is_removed_and_made_again little

is_held_by_git
is_held_without pnpm-lock.yaml
held_in_while "$APP" project_in_use pnpm pnpm run hold
held_in_while "$APP" project_in_use node program_waits
held_in_while "$APP" in_use tsc until_released "$APP/node_modules/.bin/tsc" --watch --noEmit --allowJs index.js
offered_while_beside pnpm pnpm run hold

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use pnpm pnpm run hold

runs_nothing_of_the_repository

say "a monorepo"
make_monorepo "$CODE/monorepo" "workspace:*"
cd "$CODE/monorepo"
printf '%s\n' packages: '  - apps/*' '  - packages/*' > pnpm-workspace.yaml
pnpm install
only_the_top_goes "$CODE/monorepo"

is_held_after_a_switch npm package-lock.json pnpm
comes_back "$PWD"
works_in "$PWD"

OWN=$TRIAL
begin_way "npm $(npm --version)" file=package-lock.json mark=.package-lock.json
is_held_in_a_workspace

TRIAL=$OWN passed "$RULE pnpm-lock.yaml"
