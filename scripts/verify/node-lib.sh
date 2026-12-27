#!/usr/bin/env bash
# What the trials of `node_modules` and of Next.js share, on top of projects-lib.sh.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects-lib.sh"

# A trial of `node_modules` also sets STORE, where its tool keeps the packages of all projects.

# These tools do other things when they see that they run for a service, such as to refuse a
# lockfile that has to change. Here they run as on somebody's Mac. lib.sh has looked at both.
unset CI GITHUB_ACTIONS

# begin_way <tool and version> <lockfile> [mark]: unlocks the one way of `node-modules` that has
# both, or no mark, and builds the program.
begin_way() {
  note_trial "$1"
  unlock_way "${@:2}"
  prepare
}

# Every other way is pending afterwards, whatever it was, so that none of them can stand in.
unlock_way() {
  local rule=$ROOT/rules/projects/node-modules/rule.toml
  mkdir -p "$WORK"
  awk -v file="$1" -v mark="${2:-}" -v trial="$TRIAL" '
    function flush(  one) {
      one = index(way, "\nfile = \"" file "\"\n") &&
        (mark == "" ? !index(way, "\nmark = ") : index(way, "\nmark = \"" mark "\"\n"))
      sub(/\nverified = "[^"]*"\n/, "\nverified = \"" (one ? trial : "pending") "\"\n", way)
      printf "%s", way
      found += one ? 1 : 0
      way = ""
    }
    /^\[\[again\]\]$/ { flush() }
    { way = way $0 "\n" }
    END { flush(); exit found != 1 }' "$rule" > "$WORK/rule.toml" ||
    fail "not one way for $*"
  cp "$WORK/rule.toml" "$rule"
  grep -E '^(command|file|mark|verified) = ' "$rule"
}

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

# --- The removal ---

# is_removed_and_made_again [little]: all that a trial proves of a way in APP.
is_removed_and_made_again() {
  through_the_trash
  echo "SIZES of ${CACHE[0]#"$CODE/"}: promised $PROMISED, du $(taken)"
  fingerprint "$STORE" > "$WORK/store.before"
  for_good "${1:-enough}"
  fingerprint "$STORE" > "$WORK/store.after"
  same "$WORK/store.before" "$WORK/store.after" "what the tool keeps for all projects"
  made_again
}

# What the folders take by themselves, as if they shared nothing.
taken() {
  local kilobytes
  kilobytes=$(du -skc "${CACHE[@]}" | tail -1 | cut -f 1) || return
  echo $((kilobytes * 1024))
}

# For for_good, where the tool clones each file from its store. Removing the clone gives next to
# nothing back, however large it looks, and desilt has to say so. How much became free is too coarse
# to show that it was no more, so the file system is asked what each file has for itself.
promises_little() {
  local taken private
  taken=$(taken)
  private=$(private_size "${CACHE[@]}")
  echo "the files have $private bytes for themselves, of $taken"
  head -c 1000000 /dev/urandom > "$WORK/own"
  [ "$(private_size "$WORK/own")" -ge 1000000 ] || fail "what a file has for itself is not read"
  [ "$private" -lt $((TOLERANCE / 4)) ] || fail "$private bytes would come back"
  [ "$taken" -gt $((5 * TOLERANCE)) ] || fail "$taken bytes are too few to prove anything"
  [ "$PROMISED" -lt $((TOLERANCE / 4)) ] || fail "$PROMISED bytes are promised of a shared folder"
}

# private_size <path>...: ATTR_CMNEXT_PRIVATESIZE of all files, the bytes that no clone shares.
private_size() {
  /usr/bin/perl -MFile::Find -we '
    my $sum = 0;
    find({ no_chdir => 1, wanted => sub {
      my ($asked, $told) = (pack("S2L5", 5, 0, 0, 0, 0, 0, 8), "\0" x 12);
      syscall(220, $_, $asked, $told, 12, 0x21) == 0 or die "$_: $!\n"; # getattrlist
      $sum += unpack("x4q", $told);
    } }, @ARGV);
    print "$sum\n";' "$@"
}

# comes_back <project>: removes its build folders for good, proves that nothing else in any project
# is gone or changed, and makes them again with what the scan said.
comes_back() {
  local folder
  is_offered_in "$1"
  all_but_folders > "$WORK/others.before"
  "$DESILT" clean --projects "$1" --only "$RULE" --yes --permanent
  for folder in "${FOLDERS[@]}"; do [ ! -e "$folder" ] || fail "still there: $folder"; done
  all_but_folders > "$WORK/others.after"
  same "$WORK/others.before" "$WORK/others.after" "everything else in all projects, and the Trash"
  say "made again with: $AGAIN"
  cd "$1"
  bash -c "$AGAIN"
  is_offered_in "$1"
}

all_but_folders() {
  local folder skip=(-false)
  for folder in "${FOLDERS[@]}"; do skip+=(-o -path "$folder"); done
  fingerprint "$CODE" \( "${skip[@]}" \) -prune -o
  in_trash
}

# --- What holds a folder ---

# is_held_without <lockfile>: one in the folder around a project can be of anything.
is_held_without() {
  say "$1 is only in the folder around the project"
  mv "$APP/$1" "$CODE/$1"
  is_held_in "$APP" no_record
  mv "$CODE/$1" "$APP/$1"
  is_offered_in "$APP"
}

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

program_waits() {
  WAIT=1 node index.js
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
