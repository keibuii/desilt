#!/usr/bin/env bash
# What Chrome, Edge and Brave share, as all three are built on Chromium.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/browsers.sh"

# Otherwise Chrome and Edge show a window that welcomes the user, and no page before it is closed.
# Profile and cache stay where they always are: the bookmark and the real websites are found there.
CHROMIUM_OPTIONS=(--no-first-run)

# Without the name of a profile, it would be the one that was used last.
open_browser() {
  open -a "/Applications/$BROWSER.app" --args \
    "${CHROMIUM_OPTIONS[@]}" --profile-directory="$1" "${@:2}"
}

# Has to be there before the browser is started for the first time.
make_bookmark() {
  mkdir -p "$DATA/Default"
  cat > "$DATA/Default/Bookmarks" <<END
{
  "roots": {
    "bookmark_bar": {
      "children": [{ "name": "trial", "type": "url", "url": "$BOOKMARK" }],
      "name": "Bookmarks", "type": "folder"
    },
    "other": { "children": [], "name": "Other", "type": "folder" },
    "synced": { "children": [], "name": "Mobile", "type": "folder" }
  },
  "version": 1
}
END
}

# The browser adds a checksum when it has taken the file over.
bookmark_is_there() {
  jq -e --arg address "$BOOKMARK" \
    '.checksum and .roots.bookmark_bar.children[0].url == $address' \
    "$DATA/Default/Bookmarks" > /dev/null
}

# try_chromium <profile>...
try_chromium() {
  begin_with_browser
  make_bookmark
  before_it "$@"
  held_while_open "$BROWSER.app" "${CHROMIUM_OPTIONS[@]}" --user-data-dir="$(mktemp -d)"
  clean_and_visit "$@"
}
