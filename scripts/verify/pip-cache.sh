#!/usr/bin/env bash
# Tries the rule `pip-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

VENV=$WORK/venv
WAITING=$WORK/waiting
CACHE=("$HOME/Library/Caches/pip")
AROUND=("$HOME/.config/pip" "$VENV")

# A package whose build waits, so that pip runs for as long as it does.
make_waiting_package() {
  mkdir -p "$WAITING"
  cat > "$WAITING/pyproject.toml" <<'END'
[build-system]
requires = []
build-backend = "waiting"
backend-path = ["."]
END
  cat > "$WAITING/waiting.py" <<'END'
import os, subprocess

def build_wheel(*_, **__):
    subprocess.run([os.environ["HOLD"]])
    raise SystemExit("released")
END
}

# docopt is published as source only, so pip builds it.
installs() {
  "$VENV/bin/pip" install babel docopt
}

works() {
  "$@" "$VENV/bin/python" -c 'import babel, docopt; print(babel.Locale("vi").english_name)'
}

begin "pip $(version_in "$(pip3 --version)")" pip-cache
say "which pip3 this is, and whether a virtual environment shares its cache"
ls -l "$(command -v pip3)"
pip3 --version
pip3 cache dir
mkdir -p "$HOME/.config/pip"
printf '[global]\ntimeout = 30\n' > "$HOME/.config/pip/pip.conf"
python3 -m venv "$VENV"
"$VENV/bin/pip" cache dir

say "install a package that is downloaded and one that is built"
installs
works env
make_waiting_package

is_offered pip-cache
held_while pip-cache pip3 pip3 wheel --no-deps --wheel-dir "$WORK" "$WAITING"
held_while pip-cache pip "$VENV/bin/pip" wheel --no-deps --wheel-dir "$WORK" "$WAITING"
held_while pip-cache pip python3 -m pip wheel --no-deps --wheel-dir "$WORK" "$WAITING"

clean_all pip-cache
say "what pip leaves of its cache"
find "${CACHE[@]}" -type f
# There pip notes when it last looked for a newer version of itself.
left=$(find "${CACHE[@]}" -type f ! -path "${CACHE[0]}/selfcheck/*")
[ -z "$left" ] || fail "still there: $left"

say "the environment after it"
works offline
rm -r "$VENV"
python3 -m venv "$VENV"
installs
works env

passed pip-cache
