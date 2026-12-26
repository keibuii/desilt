#!/usr/bin/env bash
# Tries the rule `playwright-browsers`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

BROWSERS=$HOME/Library/Caches/ms-playwright
CACHE=("$BROWSERS"/{chromium,chromium_headless_shell,firefox,webkit,ffmpeg}-\*)
AROUND=("$BROWSERS" "$APP")
# The last one whose browser is `Chromium.app`, and whose downloader has its older name.
OLDER=1.56.1
# Playwright passes both too. Without the second, a question about the keychain blocks Chromium.
CHROMIUM_OPTIONS=(--no-first-run --use-mock-keychain)

make_project() {
  mkdir -p "$APP"
  cd "$APP"
  npm init --yes > /dev/null
  npm install --save-dev @playwright/test
  cat > trial.spec.js <<'END'
const { test, expect } = require('@playwright/test');
const { execFileSync } = require('node:child_process');

test('opens a page', async ({ page }) => {
  await page.setContent('<h1>it works</h1>');
  await expect(page.locator('h1')).toHaveText('it works');
});

test('waits without a browser', () => {
  test.setTimeout(0);
  execFileSync(process.env.HOLD);
});
END
}

# Playwright MCP and playwright-cli keep profiles with logins beside the browsers.
make_profiles() {
  local profile
  for profile in mcp-chrome-profile mcp-chrome-1a2b3c4 daemon/trial; do
    mkdir -p "$BROWSERS/$profile/Default"
    echo 'a login' > "$BROWSERS/$profile/Default/Cookies"
  done
}

opens_a_page() {
  npx playwright test --reporter line --grep 'opens a page'
}

# held_while_open <name> <path in the cache> <option>...: with nothing but that browser running.
held_while_open() {
  local name=$1 program
  program=$(compgen -G "$BROWSERS/$2")
  shift 2
  held_while playwright-browsers "$name" until_released "$program" "$@"
}

# WebKit needs the frameworks beside it, as `pw_run.sh` there says.
webkit() {
  local folder
  folder=$(compgen -G "$BROWSERS/webkit-*")
  DYLD_FRAMEWORK_PATH=$folder DYLD_LIBRARY_PATH=$folder \
    exec "$folder/Playwright.app/Contents/MacOS/Playwright"
}

# held_while_downloading <name>: with nothing but the program that downloads. It waits to be told
# what to download, as it does when Playwright starts it.
held_while_downloading() {
  local program
  program=$(find "$APP/node_modules/playwright-core" -name "$1.js")
  [ -n "$program" ] || fail "this Playwright has no $1"
  PROGRAM=$program held_while playwright-browsers "$1" until_released \
    node -e 'require("child_process").fork(process.env.PROGRAM); setInterval(() => {}, 1000)'
}

say "make a project with chromium"
make_project
begin "Playwright $(version_in "$(npx playwright --version)")" playwright-browsers
npx playwright install chromium
make_profiles
opens_a_page
ls -A "$BROWSERS"

is_offered playwright-browsers
held_while playwright-browsers playwright npx playwright test --grep 'waits without a browser'
held_while_open chrome-headless-shell 'chromium_headless_shell-*/*/chrome-headless-shell' \
  --remote-debugging-port=0
held_while_open "Google Chrome for Testing" \
  'chromium-*/*/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing' \
  --user-data-dir="$WORK/profile" "${CHROMIUM_OPTIONS[@]}"
held_while_downloading oopBrowserDownload

clean_all playwright-browsers
is_emptied

say "the project after it"
if opens_a_page > "$WORK/test.log" 2>&1; then fail "a test passed without a browser"; fi
cat "$WORK/test.log"
grep 'npx playwright install' "$WORK/test.log"
npx playwright install
opens_a_page

say "the other browsers, and the names that an older Playwright uses"
held_while_open Nightly 'firefox-*/firefox/Nightly.app/Contents/MacOS/firefox' \
  --headless --profile "$(mktemp -d)"
held_while playwright-browsers Playwright.app until_released webkit
npm install --save-dev "@playwright/test@$OLDER"
npx playwright install chromium
held_while_open Chromium 'chromium-*/*/Chromium.app/Contents/MacOS/Chromium' \
  --user-data-dir="$WORK/older-profile" "${CHROMIUM_OPTIONS[@]}"
held_while_downloading oopDownloadBrowserMain

passed playwright-browsers
