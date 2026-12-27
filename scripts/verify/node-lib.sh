#!/usr/bin/env bash
# What the trials of `node_modules` and of Next.js share, on top of projects-lib.sh.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects-lib.sh"

# These tools do other things when they see that they run for a service, such as to refuse a
# lockfile that has to change. Here they run as on somebody's Mac. lib.sh has looked at both.
unset CI GITHUB_ACTIONS

# --- Projects ---

# make_project <folder>: a program with a package that it needs and one with a program of its own.
make_project() {
  mkdir -p "$1"
  cat > "$1/package.json" <<END
{
  "name": "trial",
  "version": "1.0.0",
  "private": true,
  "scripts": { "hold": "$HOLD" },
  "dependencies": { "semver": "7.7.2" },
  "devDependencies": { "typescript": "5.9.3" }
}
END
  cat > "$1/index.js" <<'END'
console.log(require("semver").inc("1.2.3", "patch"));
if (process.env.WAIT) require("node:child_process").spawnSync(process.env.HOLD);
END
}

works() {
  works_in "$APP"
}

works_in() {
  [ "$(node "$1/index.js")" = 1.2.4 ] || fail "the program does not work"
  [ "$("$1/node_modules/.bin/tsc" --version)" = "Version 5.9.3" ] ||
    fail "the program of a package does not work"
}

# make_monorepo <folder> <version by which one package names the other>: each of its packages needs
# another version than the root, so that every tool gives it a `node_modules` of its own.
make_monorepo() {
  make_project "$1"
  mkdir -p "$1/apps/shop" "$1/packages/cart"
  cat > "$1/apps/shop/package.json" <<END
{ "name": "shop", "version": "1.0.0", "dependencies": { "semver": "6.3.1", "cart": "$2" } }
END
  cat > "$1/packages/cart/package.json" <<'END'
{ "name": "cart", "version": "1.0.0", "dependencies": { "semver": "5.7.2" } }
END
  echo 'console.log(require("semver").SEMVER_SPEC_VERSION, require("semver/package.json").version, require("cart"));' \
    > "$1/apps/shop/index.js"
  echo 'module.exports = require("semver/package.json").version;' > "$1/packages/cart/index.js"
}

packages_work_in() {
  works_in "$1"
  [ "$(node "$1/apps/shop/index.js")" = "2.0.0 6.3.1 5.7.2" ] || fail "the packages do not work"
}

# --- What holds a folder ---

# is_held_after_a_switch <first tool> <its lockfile> <second tool>: the second one leaves the mark
# of the first where it is, so nothing shows which of them installed what is there. Ends in that
# project, with the lockfile of the first put aside.
is_held_after_a_switch() {
  say "a project that went from $1 to $3, with $2 still there"
  make_project "$CODE/from-$1"
  cd "$CODE/from-$1"
  "$1" install
  "$3" install
  shows records_of_several_tools "$PWD/node_modules"
  removes_nothing "$PWD"
  echo "without $2:"
  mv "$2" "$WORK/$2"
}

# program_waits [script]
program_waits() {
  WAIT=1 node "${1:-index.js}"
}

# Both kinds of Bun that people have. The one from npm runs under another name.
# shellcheck disable=SC2034 # The trials use it.
BUN_OF_NPM=$WORK/from-npm/bin/bun
install_bun() {
  brew_install oven-sh/bun/bun
  npm install --global --prefix "$WORK/from-npm" bun
}

# The script `yarn` of Yarn 1 asks for the name of the system, and turns into `node` a moment later.
yarn_script_waits() {
  mkdir -p "$WORK/slow"
  printf '#!/bin/sh\n"%s"\nexec /usr/bin/uname "$@"\n' "$HOLD" > "$WORK/slow/uname"
  chmod +x "$WORK/slow/uname"
  PATH=$WORK/slow:$PATH yarn run hold
}

# In a monorepo that is installed, only the folder at the top has a lockfile beside it.
only_the_top_goes() {
  cd "$1"
  echo node_modules/ > .gitignore
  git init --quiet
  packages_work_in "$1"
  shows offered "$1/node_modules"
  shows no_record "$1/apps/shop/node_modules"
  shows no_record "$1/packages/cart/node_modules"
  "$DESILT" scan --projects "$1" | tee "$WORK/text"
  grep -q '^  \[ \] 2 more node_modules .*skipped: nothing beside them says which packages' \
    "$WORK/text" || fail "the folders of the packages are not counted in one line"
  [ "$(grep -c 'node_modules ' "$WORK/text")" = 2 ] || fail "they are listed one by one as well"
  comes_back "$1"
  packages_work_in "$1"
}
