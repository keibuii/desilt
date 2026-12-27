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

# --- What holds a folder ---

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

# is_started_from_the_folder_around <what a scan has to say> <name>: Python runs from the
# environment by a relative path. It works outside of the project, so its name holds nothing.
is_started_from_the_folder_around() {
  say "$RULE while \`$2\` runs from the environment and works in the folder around the project"
  start_in "$CODE" "$2" python_waits "${CACHE[0]#"$CODE/"}/bin/python"
  shows "$1" "${CACHE[0]}"
  release
}
