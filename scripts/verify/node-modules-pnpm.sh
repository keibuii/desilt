#!/usr/bin/env bash
# Tries the way of pnpm in the rule `node-modules`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/node-lib.sh"

RULE=node-modules
CACHE=("$APP/node_modules")

npm install --global pnpm@12
begin_way "pnpm $(version_in "$(pnpm --version)")" pnpm-lock.yaml .modules.yaml
STORE=$(pnpm store path)

say "make a project with two packages"
make_project "$APP"
cd "$APP"
pnpm install
works
keep_in_git node_modules/
copy_to "$BESIDE"

# pnpm clones each file from its store.
is_removed_and_made_again promises_little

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

# pnpm leaves the mark of npm where it is, so both ways would do. Only its own is unlocked here. When
# both are, desilt names the one of npm, as it comes first in the rule.
say "a project that npm installed before, with its lockfile still there"
make_project "$CODE/switched"
cd "$CODE/switched"
npm install
pnpm install
shows offered "$PWD/node_modules"
[ -e package-lock.json ] && [ -e node_modules/.package-lock.json ] || fail "npm left nothing"
comes_back "$PWD"
works_in "$PWD"

passed "$RULE pnpm-lock.yaml"
