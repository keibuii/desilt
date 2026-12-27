#!/usr/bin/env bash
# Tries the two ways of pip in the rule `python-venv`, for `.venv` and for `venv`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/python-lib.sh"

CACHE=("$APP/.venv")
# A project whose environment is called as in older guides.
OLDER=$CODE/older
# Python as it comes from python.org, and the one without a lock from there.
PYTHON_ORG=/Library/Frameworks/Python.framework/Versions/3.11/bin/python3.11
PYTHON_ORG_FREE=$(compgen -G "/Library/Frameworks/PythonT.framework/Versions/3.*/bin/python3.*t")

# make_project <folder> <name of the environment>
make_project() {
  make_program "$1"
  cd "$1"
  python3 -m venv "$2"
  "$2/bin/pip" install psutil pygments ruff
  "$2/bin/pip" freeze > requirements.txt
  cat requirements.txt
}

# make_package <folder> <name>: something that pip can install.
make_package() {
  mkdir -p "$1/src/$2"
  echo "TEXT = 'from $2'" > "$1/src/$2/__init__.py"
  printf '%s\n' '[build-system]' 'requires = ["setuptools"]' \
    '[project]' "name = \"$2\"" 'version = "1.0"' > "$1/pyproject.toml"
}

# A path is all that the environment has of them. What it leads to is compared as well.
with_packages_from_folders() {
  local project=$CODE/editable
  say "a project that is installed with -e, and a folder outside of it"
  make_package "$project" editable
  make_package "$CODE/library" library
  cd "$project"
  python3 -m venv .venv
  .venv/bin/pip install --editable . --editable ../library
  has editable library || fail "they were not installed"
  # `pyproject.toml` may name no package at all.
  shows no_record "$project/.venv"
  removes_nothing "$project"
  printf '%s\n' '-e .' '-e ../library' > requirements.txt
  comes_back "$project"
  has editable library || fail "they are not found"
}

# pip clones into `src/` of the environment, where somebody may work on the package.
with_a_clone_inside() {
  local origin=$WORK/origin
  say "a package that pip has cloned into the environment"
  make_package "$origin" origin
  cd "$origin"
  git init --quiet
  git add .
  git -c user.name=trial -c user.email=trial@example.com commit --quiet --message start
  mkdir "$CODE/clone"
  cd "$CODE/clone"
  echo "-e git+file://$origin#egg=origin" > requirements.txt
  python3 -m venv .venv
  .venv/bin/pip install -r requirements.txt
  has origin || fail "it was not installed"
  [ -d .venv/src/origin/.git ] || fail "it was not cloned into the environment"
  shows foreign_entry "$PWD/.venv"
  removes_nothing "$PWD"
  # The name is not all that holds it.
  mv .venv/src .venv/lib/src
  shows refused "$PWD/.venv"
  removes_nothing "$PWD"
}

# leads_to <name> <python>: an environment of that Python goes, and the Python stays as it is.
leads_to() {
  local project=$CODE/$1
  say "an environment of the Python \`$1\`: $("$2" --version)"
  mkdir "$project"
  cd "$project"
  echo idna > requirements.txt
  "$2" -m venv .venv
  .venv/bin/pip install --quiet -r requirements.txt
  /bin/ls -l .venv/bin | grep python
  shows offered "$project/.venv"
  STORE=("$(base_of .venv/bin/python)")
  leaves_the_store is_removed "$project"
  is_made_again "$project"
  has idna || fail "the package is not there"
}

every_kind_of_python() {
  local name
  leads_to apple /usr/bin/python3
  leads_to python-org "$PYTHON_ORG"
  for name in 3.8 3.16; do
    uv python install "$name"
    leads_to "$name" "$(uv python find --no-project --managed-python "$name")"
  done
}

# uv can read a requirements.txt as well. Then nothing but pip is recorded, and pip has to do.
made_by_uv() {
  say "an environment that uv has filled from a requirements.txt"
  mkdir "$CODE/by-uv"
  cd "$CODE/by-uv"
  echo idna > requirements.txt
  uv venv
  uv pip install -r requirements.txt
  tell_first_level "$PWD/.venv"
  comes_back "$PWD"
  has idna || fail "the package is not there"
}

# make_project_with <package>: many people have it, and it puts a `share` into an environment.
make_project_with() {
  say "an environment with $1"
  mkdir "$CODE/with-$1"
  cd "$CODE/with-$1"
  echo "$1" > requirements.txt
  python3 -m venv .venv
  .venv/bin/pip install --quiet -r requirements.txt
}

# is_held_with_more_than_pages <package>: it puts more into `share` than manual pages, and people
# may add to that. The `etc` of it is not all that holds the environment.
is_held_with_more_than_pages() {
  make_project_with "$1"
  shows foreign_entry "$PWD/.venv"
  removes_nothing "$PWD"
  mv .venv/etc .venv/lib/etc
  tell_first_level "$PWD/.venv/share"
  is_held_for_a_folder_in_share
}

say "make a project with three packages"
make_project "$APP" .venv
PIP=$(version_in "$("$APP/.venv/bin/pip" --version)")
begin_way "pip $PIP" file=requirements.txt folder=.venv
FIRST=$TRIAL
works
keep_in_git .venv/
copy_to "$BESIDE"
# shellcheck disable=SC2034 # projects-lib.sh uses it.
STORE=("$HOME/Library/Caches/pip" "$(base_of python3)")

is_removed_and_made_again
loses_what_was_added_by_hand .venv/bin/pip install

is_held_by_git_without_its_gitignore
is_held_for_a_foreign_folder
is_held_without requirements.txt
held_in_while "$APP" project_in_use Python python_waits python3
held_in_while "$APP" project_in_use Python python_waits /usr/bin/python3
held_in_while "$APP" project_in_use Python python_waits "$PYTHON_ORG"
held_in_while "$APP" project_in_use PythonT python_waits "$PYTHON_ORG_FREE"
held_in_while "$APP" in_use Python python_waits "$APP/.venv/bin/python"
# The Python of a framework keeps the whole path in its environment.
held_from "$CODE" "$APP" in_use Python python_waits app/.venv/bin/python
held_in_while "$APP" in_use ruff until_released "$APP/.venv/bin/ruff" server
offered_while_beside Python python_waits python3

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use Python python_waits python3

runs_nothing_of_the_repository
with_packages_from_folders
with_a_clone_inside
is_held_with_more_than_pages jupyterlab
make_project_with matplotlib
brings_its_manual_pages_back matplotlib.pyplot
# PyTorch has them from this one, and is five times as large as all of the others.
make_project_with sympy
brings_its_manual_pages_back sympy
make_project_with ipython
brings_its_manual_pages_back IPython
brew_install uv
every_kind_of_python
made_by_uv

say "\`venv\`, while its way is still pending"
make_project "$OLDER" venv
shows not_verified "$OLDER/venv"
removes_nothing "$OLDER"

APP=$OLDER
CACHE=("$APP/venv")
begin_way "pip $PIP" file=requirements.txt folder=venv
shows not_verified "$COPY/.venv"
removes_nothing "$COPY"
works
keep_in_git venv/
STORE=("$HOME/Library/Caches/pip" "$(base_of python3)")
is_removed_and_made_again
loses_what_was_added_by_hand venv/bin/pip install
is_held_by_git_without_its_gitignore
is_held_for_a_foreign_folder
is_held_without requirements.txt
held_in_while "$APP" project_in_use Python python_waits python3
held_in_while "$APP" in_use Python python_waits "$APP/venv/bin/python"

SECOND=$TRIAL
TRIAL=$FIRST passed "$RULE requirements.txt .venv"
TRIAL=$SECOND passed "$RULE requirements.txt venv"
