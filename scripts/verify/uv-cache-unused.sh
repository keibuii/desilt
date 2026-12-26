#!/usr/bin/env bash
# Tries the rule `uv-cache-unused`, alone and together with `uv-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects.sh"

CACHE=("$HOME/.cache/uv")
AROUND=("$HOME/.config/uv" "$HOME/.local/share/uv" "$HOME/.local/bin" "$APP" "$WORK/script.py")

# The environments that uv made for `uvx` and for scripts, which is what goes.
environments() {
  find "${CACHE[@]}" -mindepth 2 -maxdepth 2 -type d -path '*/environments-v*'
}

brew_install uv
begin "uv $(version_in "$(uv --version)")" uv-cache-unused uv-cache
make_uv_projects

is_offered uv-cache-unused
uv_rule_is_held uv-cache-unused

environments
[ "$(environments | wc -l)" -ge 2 ] || fail "uv made no environments in its cache"
clean_a_part uv-cache-unused
[ -z "$(environments)" ] || fail "environments are left: $(environments)"

say "the projects after it"
uv_installs_work_offline
rm -r .venv
offline uv sync --offline
uv_installs_work_offline
uv_tool_and_script_run

# One command does the work of both, so only one step may be logged.
say "together with uv-cache"
is_offered uv-cache
promised=$PROMISED
remove uv-cache-unused uv-cache
[ "$(jq -r 'select(.event == "started").operation' "$WORK/logged")" = "uv cache clean" ] ||
  fail "not exactly one command ran"
echo "SPACE both: promised at least $promised, freed $FREED"
[ "$FREED" -ge $((promised - TOLERANCE)) ] || fail "less was freed than promised"
uv_cache_is_empty
uv_installs_work_offline
rm -r .venv
uv sync
uv_tool_and_script_run

passed uv-cache-unused
