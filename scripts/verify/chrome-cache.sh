#!/usr/bin/env bash
# Tries the rule `chrome-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/chromium.sh"

RULE=chrome-cache
BROWSER="Google Chrome"
DATA="$HOME/Library/Application Support/Google/Chrome"
CACHE=("$HOME/Library/Caches/Google/Chrome")
AROUND=("$HOME/Library/Application Support/Google" "$HOME/Library/Caches/Google")

try_chromium Default "Profile 1"
