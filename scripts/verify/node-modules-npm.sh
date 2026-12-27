#!/usr/bin/env bash
# Tries the ways of npm in the rule `node-modules`, with each of its two lockfiles.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/node-lib.sh"

RULE=node-modules
CACHE=("$APP/node_modules")
STORE=$HOME/.npm/_cacache

# One package that the project names by its folder, and one that somebody linked.
with_linked_packages() {
  local name
  say "a package from a folder, and one that is linked"
  for name in named linked; do
    mkdir "$CODE/$name"
    echo "{ \"name\": \"$name\", \"version\": \"1.0.0\" }" > "$CODE/$name/package.json"
    echo "module.exports = \"the $name one\";" > "$CODE/$name/index.js"
  done
  make_project "$CODE/links"
  cd "$CODE/linked"
  npm link
  cd "$CODE/links"
  npm install "file:../named"
  npm link linked
  /bin/ls -l node_modules
  finds named linked
  comes_back "$CODE/links"
  finds named
  # As `cost` says. The link was not saved in the project.
  if (finds linked) 2> /dev/null; then fail "a linked package came back, so \`cost\` says too much"; fi
}

# finds <package>...: whether a program in the current folder gets them.
finds() {
  local name
  for name in "$@"; do
    [ "$(node -p "require('$name')")" = "the $name one" ] || fail "$name is not found"
  done
}

# Deno has a way of its own, which is not tried here. So nothing that it filled may go.
is_held_after_deno() {
  say "a project of Deno"
  make_project "$CODE/deno"
  cd "$CODE/deno"
  deno install
  works_in "$PWD"
  shows not_verified "$PWD/node_modules"
  removes_nothing "$PWD"
}

NPM=$(npm --version)
begin_way "npm $NPM" file=package-lock.json mark=.package-lock.json
FIRST=$TRIAL

say "make a project with two packages"
make_project "$APP"
cd "$APP"
npm install
works
keep_in_git node_modules/
copy_to "$BESIDE"

is_removed_and_made_again

is_held_by_git
is_held_without package-lock.json
held_in_while "$APP" project_in_use node program_waits
# The script takes its packages from its own project.
held_from "$CODE" "$APP" project_in_use node program_waits app/index.js
# This is `node` too, which has written `npm run hold` over its arguments.
held_in_while "$APP" project_in_use npm npm run hold
brew_install deno
held_in_while "$APP" project_in_use deno deno task hold
held_in_while "$APP" in_use tsc until_released "$APP/node_modules/.bin/tsc" --watch --noEmit --allowJs index.js
offered_while_beside node program_waits

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use node program_waits

runs_nothing_of_the_repository
with_linked_packages
is_held_after_deno
is_held_after_a_switch npm package-lock.json deno

say "a monorepo"
make_monorepo "$CODE/monorepo" 1.0.0
cd "$CODE/monorepo"
npm pkg set --json 'workspaces=["apps/*", "packages/*"]'
npm install
only_the_top_goes "$CODE/monorepo"

say "npm-shrinkwrap.json, while its way is still pending"
cd "$APP"
npm shrinkwrap
[ ! -e package-lock.json ] || fail "both lockfiles are there"
git add .
git commit --quiet --message "another lockfile"
is_held_in "$APP" not_verified

begin_way "npm $NPM" file=npm-shrinkwrap.json mark=.package-lock.json
is_held_in "$COPY" not_verified
is_removed_and_made_again
is_held_by_git
is_held_without npm-shrinkwrap.json
held_in_while "$APP" project_in_use node program_waits

SECOND=$TRIAL
TRIAL=$FIRST passed "$RULE package-lock.json"
TRIAL=$SECOND passed "$RULE npm-shrinkwrap.json"
