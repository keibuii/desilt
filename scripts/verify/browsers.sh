#!/usr/bin/env bash
# What the trials of the browsers share. Besides CACHE and AROUND, each of them sets
#   RULE     the rule under trial
#   BROWSER  the name of the browser in /Applications
#   DATA     its folder in Application Support, where the profiles are
# and has two functions, as Firefox does both in its own way:
#   open_browser <profile> <address>...
#   bookmark_is_there
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

SITE=http://127.0.0.1:8765/
# What it has seen since the browser was started: each large file that was asked for, and what
# each page told, with the number of its visit.
SEEN=$WORK/seen
# The number of the visit. Brave opens the pages of the last time again, and they tell as well.
VISIT=0
# Opened beside it, so that the cache is not only what the trial has made for itself.
REAL_SITES=(https://www.wikipedia.org/ https://www.mozilla.org/ https://www.rust-lang.org/)
# shellcheck disable=SC2034 # The trials use it.
BOOKMARK=https://example.com/bookmark

# wait_for <seconds> <command>...: until the command succeeds.
wait_for() {
  local most=$1 looks=0
  shift
  until "$@"; do
    [ "$looks" -lt "$most" ] || fail "waited $most seconds for: $*"
    sleep 1
    looks=$((looks + 1))
  done
}

# --- The website of the trial ---

# It keeps something with the visitor in each way that a website has, but for the cookie, which
# comes from the server. On each visit it tells what it finds, and makes what is missing.
make_page() {
  cat > "$WORK/site/page.html" <<'END'
<!doctype html>
<title>visiting</title>
<h1>The page of the trial</h1>
<script type="module">
const found = {};

async function remember(name, read, write) {
  found[name] = await read() ?? null;
  if (found[name] === null) await write(crypto.randomUUID());
}

function done(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

async function openStore() {
  const opening = indexedDB.open('trial');
  opening.onupgradeneeded = () => opening.result.createObjectStore('trial');
  const database = await done(opening);
  return () => database.transaction('trial', 'readwrite').objectStore('trial');
}

async function workerIsInCharge() {
  const change = new Promise(resolve =>
    navigator.serviceWorker.addEventListener('controllerchange', resolve));
  await navigator.serviceWorker.register('/worker.js');
  if (!navigator.serviceWorker.controller) await change;
}

async function visit() {
  await remember('localStorage',
    () => localStorage.getItem('id'), id => localStorage.setItem('id', id));
  const store = await openStore();
  await remember('indexedDB', () => done(store().get('id')), id => done(store().put(id, 'id')));
  await workerIsInCharge();
  await remember('cacheOfWorker', async () => {
    const kept = await fetch('/kept');
    return kept.ok ? kept.text() : null;
  }, id => fetch('/kept', { method: 'PUT', body: id }));
  for (const number of [1, 2, 3, 4]) await (await fetch(`/large/${number}`)).arrayBuffer();
}

try { await visit(); } catch (error) { found.error = String(error); }
await fetch('/found' + location.search, { method: 'POST', body: JSON.stringify(found) });
document.title = 'visited';
</script>
END
}

# The service worker answers for /kept from its cache. The server has no such page.
make_worker() {
  cat > "$WORK/site/worker.js" <<'END'
addEventListener('install', () => skipWaiting());
addEventListener('activate', event => event.waitUntil(clients.claim()));
addEventListener('fetch', event => {
  if (new URL(event.request.url).pathname === '/kept') event.respondWith(kept(event.request));
});

async function kept(request) {
  const cache = await caches.open('trial');
  if (request.method === 'PUT') await cache.put('/kept', new Response(await request.text()));
  return await cache.match('/kept') ?? new Response('', { status: 404 });
}
END
}

make_server() {
  cat > "$WORK/site/server.py" <<'END'
import http.server, json, os, pathlib, re, sys, uuid

seen = sys.argv[1]
folder = pathlib.Path(__file__).parent
files = {"/": ("page.html", "text/html"), "/worker.js": ("worker.js", "text/javascript")}
large = os.urandom(10_000_000)


def note(**what):
    with open(seen, "a") as file:
        print(json.dumps(what), file=file)


class Site(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        path = self.path.partition("?")[0]
        if path in files:
            name, kind = files[path]
            headers = {"Content-Type": kind, "Cache-Control": "no-store"}
            self.answer(200, (folder / name).read_bytes(), headers)
        elif path.startswith("/large/"):
            note(asked=path)
            self.answer(200, large, {"Cache-Control": "public, max-age=31536000, immutable"})
        else:
            self.answer(404, b"", {})

    # As with a login, the answer brings the cookie, and only to those who have none.
    def do_POST(self):
        found = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        cookie = re.search(r"\blogin=([\w-]+)", self.headers.get("Cookie", ""))
        found["cookie"] = cookie and cookie[1]
        new = f"login={uuid.uuid4()}; Max-Age=31536000; Path=/; HttpOnly; SameSite=Lax"
        self.answer(204, b"", {} if cookie else {"Set-Cookie": new})
        note(visit=self.path.partition("?visit=")[2], found=found)

    def answer(self, code, body, headers):
        self.send_response(code)
        for name, value in headers.items():
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


http.server.ThreadingHTTPServer(("127.0.0.1", 8765), Site).serve_forever()
END
}

start_site() {
  say "start the website of the trial"
  mkdir -p "$WORK/site"
  make_page
  make_worker
  make_server
  python3 "$WORK/site/server.py" "$SEEN" > "$WORK/site.log" 2>&1 &
  curl --silent --retry 20 --retry-connrefused --output /dev/null "$SITE"
}

# --- The browser ---

# Homebrew marks what it downloads, on GitHub's image too. macOS then asks whether to open it.
open_without_asking() {
  xattr -dr com.apple.quarantine "/Applications/$1"
}

# program_of <application>: the path of what it runs.
program_of() {
  local contents="/Applications/$1/Contents"
  echo "$contents/MacOS/$(plutil -extract CFBundleExecutable raw "$contents/Info.plist")"
}

begin_with_browser() {
  open_without_asking "$BROWSER.app"
  begin "$BROWSER $(version_in "$("$(program_of "$BROWSER.app")" --version)")" "$RULE"
}

# Quits the browser as the user does, and waits until nothing of it runs any more. A signal ends
# it too, but Chrome then leaves its lock behind in the profile.
quit_browser() {
  osascript -e "quit app \"/Applications/$BROWSER.app\""
  until_ended "$BROWSER.app"
}

# What a browser has started can outlast it. Edge brings a program along that updates it, and
# that one was still at work a minute after Edge was quit.
until_ended() {
  wait_for 180 has_ended "$1"
}

has_ended() {
  ! pgrep -qf "/$1/"
}

page_has_told() {
  grep -qF "\"visit\": \"$VISIT\"" "$SEEN"
}

# Each entry of the cache has the address in it. Without a folder, grep would search the one that
# the script runs in, where the addresses are too.
cache_holds() {
  local address IFS=$'\n'
  [ -n "$(folders)" ] || return 1
  for address in "$@"; do
    # shellcheck disable=SC2046 # One argument for each line.
    grep -rqaF "$address" $(folders) || return 1
  done
}

# visit <profile> [<address>...]: starts the browser with the page of the trial and the other
# addresses, and quits it once the page has told what it found and the others are in the cache.
# Notes what the page found, and which large files the browser asked for.
visit() {
  VISIT=$((VISIT + 1))
  : > "$SEEN"
  open_browser "$1" "$SITE?visit=$VISIT" "${@:2}"
  wait_for 90 page_has_told
  [ $# = 1 ] || wait_for 90 cache_holds "${@:2}"
  # The browser may still be busy with the last answer.
  sleep 3
  quit_browser
  is_told_in_one_way
  jq -sc --arg visit "$VISIT" '{
    found: (map(select(.visit == $visit)) | first.found),
    asked: (map(.asked // empty) | unique)
  }' "$SEEN" | tee "$WORK/visit"
}

# A page can be loaded more than once in a visit, and each time it tells what it found. When that is
# not the same each time, nobody can say which of it the user would see.
is_told_in_one_way() {
  local reports
  reports=$(jq -cS --arg visit "$VISIT" 'select(.visit == $visit).found' "$SEEN" | sort -u)
  [ -n "$reports" ] || fail "visit $VISIT told nothing"
  [ "$(wc -l <<< "$reports")" -eq 1 ] ||
    fail "visit $VISIT was told in different ways:"$'\n'"$reports"
}

# last_visit <filter of jq> <what is wrong otherwise>
last_visit() {
  jq -e "$1" "$WORK/visit" > /dev/null || fail "$2"
}

# first_visits <profile>: the second visit is the proof that the browser keeps what it is given
# when it is started again, and that a visit shows it. The one after the cleaning is compared
# with it.
first_visits() {
  say "the first visits as $1"
  visit "$1" "${REAL_SITES[@]}"
  last_visit '.found == {cookie: null, localStorage: null, indexedDB: null, cacheOfWorker: null}' \
    "a new profile brought something with it, or the page has a fault"
  last_visit '.asked | length == 4' "the large files were not asked for"
  visit "$1"
  last_visit '.found | .cookie and .localStorage and .indexedDB and .cacheOfWorker' \
    "the browser does not keep what the page gave it"
  last_visit '.asked == []' "the large files did not come from the cache"
  jq .found "$WORK/visit" > "$WORK/found.$1"
}

# visits_after_it <profile>: whoever was signed in still is, and the cache is filled again.
visits_after_it() {
  say "visits as $1 after it"
  visit "$1"
  brought_the_same "$1"
  last_visit '.asked | length == 4' "the large files were still in the cache"
  visit "$1"
  brought_the_same "$1"
  last_visit '.asked == []' "the cache was not filled again"
}

brought_the_same() {
  jq .found "$WORK/visit" > "$WORK/found.after"
  same "$WORK/found.$1" "$WORK/found.after" "what a website finds as $1"
}

# What the rule names, for somebody to judge whether all of it is cache: every folder, and what
# else lies down to three levels deep. Firefox names each entry by a hash, which tells nothing.
show_cache() {
  local folder
  say "what the rule names"
  while IFS= read -r folder; do
    /usr/bin/find -E "$folder" \( -type d -o -depth -4 \) ! -regex '.*/[0-9A-F]{40}' \
      -exec du -sh {} +
  done < <(folders)
}

# held_while_open <application> <option>...: with nothing but that one running. The options lead
# to a profile elsewhere, as the browser would change the cache while it is compared.
held_while_open() {
  local app=$1
  shift
  # An edition of Firefox is held by the name of its process too, so a wrong name would not show.
  grep -qF "\"$app\"" "$ROOT/rules/macos/$RULE/rule.toml" || fail "the rule does not name $app"
  held_while "$RULE" "$app" open_until_released "$app" "$@"
}

open_until_released() {
  until_released "$(program_of "$1")" "${@:2}" || true
  until_ended "$1"
}

# Edge installs a program that updates it, and Chrome can do the same. launchd starts it at any
# time, and it writes beside the profile.
stop_updaters() {
  local job
  for job in $(launchctl list | awk '/(Google|Edge|Brave).*Updater/ { print $3 }'); do
    echo "stop $job"
    launchctl bootout "gui/$UID/$job"
  done
  wait_for 60 updaters_have_ended
}

updaters_have_ended() {
  ! pgrep -qf 'Updater\.app/'
}

has_bookmark() {
  bookmark_is_there || fail "the bookmark is gone"
  echo "the bookmark is there"
}

# --- The two halves of a trial ---

# before_it <profile>...
before_it() {
  local profile
  start_site
  for profile in "$@"; do first_visits "$profile"; done
  has_bookmark
  show_cache
  is_offered "$RULE"
}

# clean_and_visit <profile>...: the removal, and all that has to be as before.
clean_and_visit() {
  local profile
  stop_updaters
  clean_all "$RULE"
  is_emptied
  for profile in "$@"; do visits_after_it "$profile"; done
  has_bookmark
  show_cache
  passed "$RULE"
}
