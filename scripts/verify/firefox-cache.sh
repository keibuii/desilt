#!/usr/bin/env bash
# Tries the rule `firefox-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/browsers.sh"

RULE=firefox-cache
BROWSER=Firefox
DATA="$HOME/Library/Application Support/Firefox"
CACHE=("$HOME/Library/Caches/Firefox/Profiles/*/cache2")
AROUND=("$DATA" "$HOME/Library/Caches/Firefox" "$HOME/Library/Caches/Mozilla")
# The profile that Firefox makes for itself, and the only one that is used here.
PROFILE=default-release

# There is one profile only, so its name is left out.
open_browser() {
  open -a "/Applications/$BROWSER.app" --args "${@:2}"
}

policy() {
  defaults write org.mozilla.firefox "$@"
}

set_policies() {
  policy EnterprisePoliciesEnabled -bool true
  # So that it stays the version that is tried.
  policy DisableAppUpdate -bool true
  # Until somebody agrees to them, a window about them covers the page.
  policy SkipTermsOfUse -bool true
  # Firefox opens pages once more in the background to make small pictures of them, and without
  # their cookies. The server cannot tell that from a visit that has lost everything.
  policy Preferences -dict browser.pagethumbnails.capturing_disabled \
    '<dict><key>Value</key><true/><key>Status</key><string>default</string></dict>'
}

# Only a policy can give Firefox a bookmark from outside. It does so from the second start on, as
# the first one makes the bookmarks that every new profile has. Then the policy is taken back:
# with it, Firefox would make the bookmark again whenever it is gone.
make_bookmark() {
  say "make a bookmark"
  start_until_bookmarked https://www.mozilla.org/about/
  policy Bookmarks -array \
    "<dict><key>Title</key><string>trial</string><key>URL</key><string>$BOOKMARK</string></dict>"
  start_until_bookmarked "$BOOKMARK"
  defaults delete org.mozilla.firefox Bookmarks
}

start_until_bookmarked() {
  open_browser "$PROFILE" about:blank
  wait_for 60 is_bookmarked "$1"
  quit_browser
}

# Read from a copy, as a look into the database can change it.
is_bookmarked() {
  local copy
  copy=$(mktemp -d)
  cp "$DATA"/Profiles/*."$PROFILE"/places.sqlite* "$copy" || return 1
  [ "$(sqlite3 "$copy/places.sqlite" "select count(*) from moz_bookmarks
    join moz_places on moz_places.id = fk where url = '$1'")" = 1 ]
}

bookmark_is_there() {
  is_bookmarked "$BOOKMARK"
}

brew_install --cask firefox@developer-edition firefox@nightly
begin_with_browser
set_policies
make_bookmark
before_it "$PROFILE"
for app in Firefox.app "Firefox Developer Edition.app" "Firefox Nightly.app"; do
  open_without_asking "$app"
  held_while_open "$app" --profile "$(mktemp -d)"
done
clean_and_visit "$PROFILE"
