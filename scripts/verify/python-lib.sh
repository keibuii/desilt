#!/usr/bin/env bash
# What the trials of Python environments share, on top of projects-lib.sh.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects-lib.sh"

RULE=python-venv
# These tools run here as on somebody's Mac, not as for a service. lib.sh has looked at both.
unset CI GITHUB_ACTIONS

# --- Projects ---

# make_program <folder>: it needs a package with something compiled in it. A trial installs this
# one, one whose program is a script for Python, and one whose program is large and no script.
make_program() {
  mkdir -p "$1"
  cat > "$1/app.py" <<'END'
import os
import sys

import psutil

# Only what is compiled in the package can ask the system for this.
print(psutil.Process().ppid() == os.getppid(), sys.prefix)
END
}

works() {
  works_in "$APP"
}

# works_in <project>: with the Python of its environment, which finds the packages in there.
works_in() {
  local environment=$1/${CACHE[0]##*/}
  [ "$("$environment/bin/python" "$1/app.py")" = "True $environment" ] ||
    fail "the program does not work"
  [[ $("$environment/bin/pygmentize" -V) == "Pygments version "* ]] ||
    fail "the program of a package, a script, does not work"
  [[ $("$environment/bin/ruff" --version) == "ruff "* ]] ||
    fail "the program of a package does not work"
}

# has <package>...: whether the environment of the current project has all of these.
has() {
  "${CACHE[0]##*/}/bin/python" -c 'import importlib, sys
for name in sys.argv[1:]: importlib.import_module(name)' "$@" 2> /dev/null
}

# has_not <package>...: whether it has none of them.
has_not() {
  local name
  for name in "$@"; do
    if has "$name"; then fail "$name is still there, so \`cost\` says too much"; fi
  done
}

# base_of <python>: the folder of the Python that it runs, or that its environment leads to.
base_of() {
  local base
  base=$("$1" -c 'import sys; print(sys.base_prefix)') || return
  (cd "$base" && pwd -P)
}

# --- The removal ---

# loses_what_was_added_by_hand <command that installs a package>...: as `cost` says.
loses_what_was_added_by_hand() {
  say "a package that was added by hand"
  cd "$APP"
  "$@" humanize
  has humanize || fail "it was not installed"
  comes_back "$APP"
  has_not humanize
  works
}

# brings_its_manual_pages_back <package>: the environment of the current project has a `share` with
# `man` alone in it. It goes and comes back as any other, until somebody keeps something in `share`.
brings_its_manual_pages_back() {
  tell_first_level "$PWD/.venv/share"
  [ "$(/bin/ls -A .venv/share)" = man ] || fail "there is not just \`man\` in it"
  manual_pages > "$WORK/pages.before"
  [ -s "$WORK/pages.before" ] || fail "there is no manual page"
  comes_back "$PWD"
  has "$1" || fail "the package is not there"
  manual_pages > "$WORK/pages.after"
  same "$WORK/pages.before" "$WORK/pages.after" "the manual pages"
  mkdir .venv/share/a-folder-of-mine
  echo mine > .venv/share/a-folder-of-mine/plan.txt
  is_held_for_a_folder_in_share
}

# Those of the current project, with what is in them.
manual_pages() {
  (cd .venv/share/man && find . -type f -exec shasum -a 256 {} + | LC_ALL=C sort)
}

# --- What holds a folder ---

# In the current project. The scan has to name something in `share`.
is_held_for_a_folder_in_share() {
  shows foreign_entry "$PWD/.venv"
  [[ $(jq -r .hold.message <<< "$FOUND") == *'`share/'* ]] || fail "it does not name what is in \`share\`"
  removes_nothing "$PWD"
}

# uv and Python put a `.gitignore` into each environment, which has Git ignore all of it whatever
# the project says. So both have to be away before Git sees anything.
is_held_by_git_without_its_gitignore() {
  is_held_when_committed
  say "only the environment itself has Git ignore it"
  mv .gitignore "$WORK/gitignore"
  comes_back "$APP"
  works
  mv "$WORK/gitignore" .gitignore
  mv "${CACHE[0]}/.gitignore" "$WORK/gitignore.inside"
  is_held_when_not_ignored
  mv "$WORK/gitignore.inside" "${CACHE[0]}/.gitignore"
}

# python_waits <python>
python_waits() {
  "$1" -c 'import os, subprocess; subprocess.run([os.environ["HOLD"]])'
}
