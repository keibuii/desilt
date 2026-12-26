#!/usr/bin/env bash
# Tries the rule `uv-cache`, with the uv of today and with the oldest one that can be asked.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects.sh"

# The first uv that has both `uv cache dir` and `uv cache clean`.
OLDEST=0.1.6
OLD_VENV=$WORK/old-venv
CACHE=("$HOME/.cache/uv")
AROUND=("$HOME/.config/uv" "$HOME/.local/share/uv" "$HOME/.local/bin" "$APP" "$WORK/script.py")

install_the_oldest_uv() {
  local folder=$WORK/uv-$OLDEST
  mkdir -p "$folder"
  curl -fsSL "https://github.com/astral-sh/uv/releases/download/$OLDEST/uv-aarch64-apple-darwin.tar.gz" |
    tar -xz -C "$folder"
  PATH=$(dirname "$(find "$folder" -type f -name uv)"):$PATH
  hash -r
}

# It knows no projects, only environments.
old_uv_installs() {
  VIRTUAL_ENV=$OLD_VENV uv pip install babel docopt
}

brew_install uv
begin "uv $(version_in "$(uv --version)")" uv-cache
make_uv_projects

is_offered uv-cache
uv_rule_is_held uv-cache

clean_all uv-cache
uv_cache_is_empty

say "the projects after it"
uv_installs_work_offline
rm -r .venv
uv sync
uv_tool_and_script_run
uv_installs_work_offline

install_the_oldest_uv
say "the same with $(uv --version)"
CACHE=("$(uv cache dir)")
echo "its cache: ${CACHE[*]}"
AROUND+=("$OLD_VENV")
uv venv --python "$(compgen -G "$RUNNER_TOOL_CACHE/Python/3.11.*/arm64/bin/python3.11")" "$OLD_VENV"
old_uv_installs
VIRTUAL_ENV=$OLD_VENV uv pip install ruff
VIRTUAL_ENV=$OLD_VENV uv pip uninstall ruff
clean_all uv-cache
is_emptied
offline "$OLD_VENV/bin/python" -c 'import babel, docopt'
rm -r "$OLD_VENV"/lib/python3.11/site-packages/{babel,docopt}*
old_uv_installs
offline "$OLD_VENV/bin/python" -c 'import babel, docopt'

passed uv-cache
