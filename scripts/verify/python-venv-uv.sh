#!/usr/bin/env bash
# Tries the way of uv in the rule `python-venv`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/python-lib.sh"

CACHE=("$APP/.venv")

# make_project <folder>
make_project() {
  make_program "$1"
  cd "$1"
  uv init --bare
  uv add psutil pygments
  uv add --dev ruff
}

# uv writes this file for those who go on with pip. Then nothing shows which of them installed
# what is there.
with_requirements_as_well() {
  say "a project of uv that has a requirements.txt too"
  make_project "$CODE/exported"
  uv export --quiet --output-file requirements.txt
  shows records_of_several_tools "$PWD/.venv"
  removes_nothing "$PWD"
  echo "without it:"
  mv requirements.txt "$WORK/requirements.txt"
  comes_back "$PWD"
  works_in "$PWD"
}

# What `uv sync` leaves out, as `cost` says.
with_more_than_the_project_needs() {
  say "a workspace, with all of its extras, groups and members installed"
  mkdir "$CODE/workspace"
  cd "$CODE/workspace"
  uv init --bare
  uv init --bare packages/cart
  (cd packages/cart && uv add humanize)
  uv add idna
  uv add --optional more six
  uv add --group docs markupsafe
  uv sync --all-packages --all-extras --all-groups
  has idna six markupsafe humanize || fail "not all of it was installed"
  comes_back "$PWD"
  has idna || fail "a package of the project is not there"
  has_not six markupsafe humanize
}

with_manual_pages() {
  say "a package that puts manual pages into the environment"
  mkdir "$CODE/pages"
  cd "$CODE/pages"
  uv init --bare
  uv add fonttools
  brings_its_manual_pages_back fontTools
}

# is_known_but_not_tried <command that writes a requirements.txt>...: another tool has filled the
# environment of the current project.
is_known_but_not_tried() {
  shows not_verified "$PWD/.venv"
  removes_nothing "$PWD"
  echo "with a requirements.txt:"
  "$@"
  cat requirements.txt
  shows records_of_several_tools "$PWD/.venv"
  removes_nothing "$PWD"
}

# Their own ways are pending, so nothing that they have filled may go.
with_other_tools() {
  uv tool install pdm
  uv tool install poetry
  PATH=$HOME/.local/bin:$PATH

  say "a project of PDM"
  mkdir "$CODE/pdm"
  cd "$CODE/pdm"
  pdm init --non-interactive
  pdm add idna
  is_known_but_not_tried pdm export --output requirements.txt

  say "a project of Poetry"
  mkdir "$CODE/poetry"
  cd "$CODE/poetry"
  poetry init --no-interaction --dependency idna
  POETRY_VIRTUALENVS_IN_PROJECT=true poetry install --no-root
  is_known_but_not_tried cp "$WORK/requirements.txt" .
}

brew_install uv
uv python install
PYTHON=$(uv python find --managed-python)

say "make a project with three packages"
make_project "$APP"
begin_way "uv $(version_in "$(uv --version)")" file=uv.lock folder=.venv
works
keep_in_git .venv/
copy_to "$BESIDE"
# shellcheck disable=SC2034 # projects-lib.sh uses it.
STORE=("$HOME/.cache/uv" "$(base_of .venv/bin/python)")

# uv clones each file from its cache.
is_removed_and_made_again little
loses_what_was_added_by_hand uv pip install

is_held_by_git_without_its_gitignore
is_held_for_a_foreign_folder
# `pyproject.toml` is still there, and may name no package at all.
is_held_without uv.lock
held_in_while "$APP" project_in_use uv uv run --no-sync "$HOLD"
held_in_while "$APP" project_in_use "$(basename "$PYTHON")" python_waits "$PYTHON"
# Without the lock of the interpreter, for debugging, and two other implementations.
for name in 3.15t 3.15d pypy graalpy; do
  uv python install "$name"
  other=$(uv python find --no-project --managed-python "$name")
  held_in_while "$APP" project_in_use "$(basename "$other")" python_waits "$other"
done
held_in_while "$APP" in_use "$(basename "$PYTHON")" python_waits "$APP/.venv/bin/python"
# This Python leaves no other path that leads into the environment than the one it was run by.
held_from "$CODE" "$APP" in_use "$(basename "$PYTHON")" python_waits app/.venv/bin/python
held_in_while "$APP" in_use "$(basename "$PYTHON")" python_waits .venv/bin/python
held_in_while "$APP" in_use ruff until_released "$APP/.venv/bin/ruff" server
offered_while_beside uv uv run --no-sync "$HOLD"

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use uv uv run --no-sync "$HOLD"

runs_nothing_of_the_repository
with_requirements_as_well
with_more_than_the_project_needs
with_manual_pages
with_other_tools

passed "$RULE uv.lock .venv"
