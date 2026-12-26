#!/usr/bin/env bash
# Tries the rule `brave-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/chromium.sh"

RULE=brave-cache
BROWSER="Brave Browser"
DATA="$HOME/Library/Application Support/BraveSoftware/Brave-Browser"
CACHE=("$HOME/Library/Caches/BraveSoftware/Brave-Browser")
AROUND=("$HOME/Library/Application Support/BraveSoftware" "$HOME/Library/Caches/BraveSoftware")

brew_install --cask brave-browser
try_chromium Default
