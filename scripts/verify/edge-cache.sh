#!/usr/bin/env bash
# Tries the rule `edge-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/chromium.sh"

RULE=edge-cache
BROWSER="Microsoft Edge"
DATA="$HOME/Library/Application Support/Microsoft Edge"
CACHE=("$HOME/Library/Caches/Microsoft Edge")
UPDATER_CACHE=$HOME/Library/Caches/com.microsoft.EdgeUpdater
AROUND=("$DATA" "$HOME/Library/Application Support/Microsoft" "$UPDATER_CACHE")

# The updater makes it some minutes after the first start, and AROUND needs it to be there.
mkdir -p "$UPDATER_CACHE"
try_chromium Default
