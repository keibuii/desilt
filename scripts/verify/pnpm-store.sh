#!/usr/bin/env bash
# Tries the rule `pnpm-store`, which keeps what a project or a global tool still uses.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

export PNPM_HOME=$HOME/Library/pnpm
PATH=$PNPM_HOME/bin:$PATH
# The first pnpm that the rule lets clean, and the last one that it does not.
FIRST_ALLOWED=12.23.0
LAST_HELD=12.22.0
# A project that is removed before the clean.
GONE=$WORK/gone
# One whose packages are not in its own folder, but in `links` of the store.
SHARED=$WORK/shared
# Two more like that, which pnpm cannot find during a clean: one was moved here, and one lies on a
# disk that is not connected.
MOVED=$WORK/moved
DISK=/Volumes/trial
AWAY=$DISK/app
# One that asks for an older pnpm, which pnpm then downloads and runs.
PINNED=$WORK/pinned
OLDER=12.20.0
AROUND=("$PNPM_HOME/global" "$PNPM_HOME/bin" "$HOME/Library/Preferences/pnpm"
  "$APP" "$SHARED" "$PINNED")
# https://pnpm.io/cli/store and the changelog of pnpm: its list of known packages always goes, and
# a pnpm that no project has run since the last prune.
GONE_TOO=("$HOME/Library/Caches/pnpm/metadata*" "$HOME/Library/Caches/pnpm/v*/metadata*"
  "$PNPM_HOME/package-manager-store/*")

# use <version>: makes this the pnpm in PATH.
use() {
  say "with pnpm $1"
  npm install --global "pnpm@$1"
  cd "$WORK"
  [ "$(pnpm --version)" = "$1" ] || fail "the pnpm in PATH is not $1"
  [ "$(pnpm store path)" = "${CACHE[0]}" ] || fail "pnpm $1 has another store"
}

# make <folder> <package>: a project with one dependency.
make() {
  mkdir -p "$1"
  cd "$1"
  [ -e package.json ] || npm init --yes > /dev/null
  pnpm add "$2"
}

# make_shared <folder> <package> [setting]: one whose package is in `links` of the store.
make_shared() {
  mkdir -p "$1"
  printf '%s\n' 'virtualStoreType: global' "${3:-}" > "$1/pnpm-workspace.yaml"
  make "$1" "$2"
  in_links "$1/node_modules/${2%@*}"
}

make_moved() {
  make_shared "$WORK/before" picocolors@1.1.1
  mv "$WORK/before" "$MOVED"
  AROUND+=("$MOVED")
  works "$MOVED" picocolors
}

make_away() {
  hdiutil create -size 100m -fs APFS -volname "${DISK##*/}" "$WORK/disk.dmg"
  hdiutil attach "$WORK/disk.dmg"
  # Unless it is told, pnpm uses a store on the disk of the project.
  make_shared "$AWAY" sisteransi@1.0.5 "storeDir: ${CACHE[0]%/*}"
  works "$AWAY" sisteransi
  cd "$WORK"
  hdiutil detach "$DISK"
}

# works <project> <package>: whether it finds the package without the network.
works() {
  cd "$1"
  offline node -e 'require(process.argv[1]); console.log("works:", process.cwd())' "$2"
}

# needs_an_install <project> <package>: proves what `cost` says of a project that was not found.
needs_an_install() {
  if works "$1" "$2"; then fail "$1 still works, though \`cost\` says that it does not"; fi
  echo "does not work after the clean: $1"
  pnpm install --frozen-lockfile
  works "$1" "$2"
}

make_pinned() {
  mkdir -p "$PINNED"
  echo "{ \"name\": \"pinned\", \"packageManager\": \"pnpm@$OLDER\" }" > "$PINNED/package.json"
  make "$PINNED" ms@2.1.3
  runs_the_older_pnpm
}

runs_the_older_pnpm() {
  [ "$(cd "$PINNED" && pnpm --version)" = "$OLDER" ] || fail "pnpm did not switch to $OLDER"
}

older_pnpm_is_there() {
  [ -n "$(find "$PNPM_HOME/package-manager-store" -path "*/pnpm/$OLDER")" ]
}

in_links() {
  local real
  real=$(cd -P "$1" && pwd)
  echo "$1 leads to $real"
  [[ $real == "${CACHE[0]}"/links/* ]] || fail "it is not in the links of the store"
}

# The copy that the store has of a file. Its name there is the SHA-512 of what it holds.
stored() {
  local sum
  sum=$(shasum -a 512 "$1" | cut -d ' ' -f 1)
  find "${CACHE[@]}" -type f -path "*/${sum:0:2}/${sum:2}*"
}

all_work_offline() {
  cd "$APP"
  offline node -e 'console.log(require("lodash").camelCase("the project works"))'
  cd "$SHARED"
  offline node -e 'console.log("the shared one too:", require("semver").inc("1.2.3", "major"))'
  cd "$PINNED"
  offline node -e 'console.log("and the pinned one:", require("ms")("2 days"))'
  offline cowsay "and the global tool"
}

# reinstalls_offline <folder>
reinstalls_offline() {
  cd "$1"
  rm -r node_modules
  offline pnpm install --offline --frozen-lockfile
}

what_pnpm_has() {
  find "$PNPM_HOME" "$HOME/Library/Caches/pnpm" -maxdepth 3 -not -path '*/files/*' | LC_ALL=C sort
}

# Notes the files of the store that a clean has to keep, and the one that it has to remove.
make_all() {
  say "make four projects and a global tool, and remove one project"
  make "$GONE" typescript@5.9.3
  make "$APP" lodash
  make_shared "$SHARED" semver@7.7.2
  make_pinned
  pnpm add --global cowsay@1.6.0
  in_links "$PNPM_HOME"/global/v11/*/node_modules/cowsay
  pnx --package semver semver 1.2.3
  KEPT=$(stored "$APP/node_modules/lodash/lodash.js")
  UNUSED=$(stored "$GONE/node_modules/typescript/lib/typescript.js")
  [ -n "$KEPT" ] && [ -n "$UNUSED" ] || fail "the store does not have both packages"
  rm -r "$GONE"
  all_work_offline
  what_pnpm_has
}

clean_what_is_unused() {
  clean_a_part pnpm-store
  [ ! -e "$UNUSED" ] || fail "the package of the removed project is still there"
  [ -e "$KEPT" ] || fail "the package of the other project is gone"
  say "the projects and the tool after it"
  what_pnpm_has
  all_work_offline
}

npm install --global pnpm@12
NEWEST=$(version_in "$(pnpm --version)")
begin "pnpm $NEWEST" pnpm-store
CACHE=("$(pnpm store path)")
echo "the store: ${CACHE[*]}"
mkdir -p "$HOME/Library/Preferences/pnpm"
echo 'fetch-retries=3' > "$HOME/Library/Preferences/pnpm/rc"

use "$FIRST_ALLOWED"
make_all
use "$LAST_HELD"
is_held pnpm-store precheck_failed
use "$FIRST_ALLOWED"
clean_what_is_unused

use "$NEWEST"
make_all
make_moved
make_away
is_offered pnpm-store
cd "$APP"
held_while pnpm-store pnpm pnpm exec "$HOLD"
held_while pnpm-store pn pn exec "$HOLD"
held_while pnpm-store pnpx pnpx --package semver --shell-mode "$HOLD"
held_while pnpm-store pnx pnx --package semver --shell-mode "$HOLD"

clean_what_is_unused
needs_an_install "$MOVED" picocolors
hdiutil attach "$WORK/disk.dmg"
needs_an_install "$AWAY" sisteransi
reinstalls_offline "$APP"
reinstalls_offline "$SHARED"
all_work_offline
pnx --package semver semver 1.2.3
make "$GONE" typescript@5.9.3
[ "$(node -p 'require("typescript").version')" = 5.9.3 ] || fail "the removed package does not work"

# No project has run the older pnpm since the last time, so now that goes as well.
say "once more"
older_pnpm_is_there || fail "the older pnpm is not where it is looked for"
clean_a_part pnpm-store
if older_pnpm_is_there; then fail "the older pnpm is still there, though \`cost\` says that it goes"; fi
what_pnpm_has
all_work_offline
works "$MOVED" picocolors
works "$AWAY" sisteransi
runs_the_older_pnpm
cd "$PINNED"
rm -r node_modules
pnpm install --frozen-lockfile
all_work_offline

passed pnpm-store
