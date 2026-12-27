#!/usr/bin/env bash
# What the trials in this folder share. Each of them sources it first.
#
# A trial removes real caches for good. So it runs only on a machine that GitHub makes for one
# job and destroys afterwards: a self-hosted runner can be somebody's own Mac.
if [ "${GITHUB_ACTIONS:-}" != true ] || [ "${RUNNER_ENVIRONMENT:-}" != github-hosted ]; then
  echo "refused: a trial removes real caches, so it runs only on a machine hosted by GitHub" >&2
  exit 1
fi

# From here on there are only definitions. A trial sets two lists of its own:
#   CACHE   what the rule names, where a `*` is allowed
#   AROUND  what has to stay as it is, except for what CACHE names in it
# and may set two more, each entry with the reason:
#   REWRITTEN  single files in AROUND that the tool itself writes when it is asked
#   GONE_TOO   what the tool's own cleaning removes besides CACHE
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
DESILT=$ROOT/target/release/desilt
LOG=$HOME/Library/Logs/desilt/operations.jsonl
# The notes of the trial, and its project.
WORK=$HOME/trial
# shellcheck disable=SC2034 # The trials use it.
APP=$WORK/app
# Says that it runs, and then waits to be released. A tool that has to be seen running starts it.
export HOLD=$WORK/hold
# Made at the moment from which the free space is measured.
START=$WORK/start
# Where macOS removes files of its own at any time: the index of Spotlight, what Siri suggests, its
# record of what is done on the Mac, the folders that its services name after Apple, for downloads,
# logs and locks, the temporary folders of Apple's own programs, the file that it writes before it
# puts it in the place of the list of disks in Finder's sidebar, and what its media services unpack.
MACOS=("$HOME/Library/Metadata/CoreSpotlight" "$HOME/Library/Suggestions" "$HOME/Library/Biome"
  "$HOME/Library/Caches/com.apple.*" "$HOME/Library/Caches/CloudKit/com.apple.*"
  "$HOME/Library/Logs/com.apple.*"
  "$HOME/Library/Group Containers/group.com.apple.*"
  "$HOME/Library/Containers/com.apple.*/Data/tmp"
  "$HOME/Library/Application Support/com.apple.sharedfilelist/*.sb-*"
  "$HOME/Library/AppleMediaServices/Engagement/*/output/app.bundle/JetPackResourceBundles/*")
# How much less than promised may be freed, as other programs write to the disk meanwhile.
TOLERANCE=4000000

set -E
trap 'echo "stopped at ${BASH_SOURCE[0]##*/}:$LINENO" >&2' ERR

say() {
  printf '\n== %s\n' "$*"
}

fail() {
  printf 'FAILED: %s\n' "$*" >&2
  exit 1
}

# The first version number in a text.
version_in() {
  [[ $1 =~ [0-9]+(\.[0-9]+)+ ]] || fail "no version in: $1"
  echo "${BASH_REMATCH[0]}"
}

# begin <tool and version> <rule>...: unlocks the rules in this copy, and builds the program.
# A pending rule cannot be cleaned. One that has a trial already is tried as it is.
begin() {
  note_trial "$1"
  shift
  local id file
  for id in "$@"; do
    # No two rules share an id, whichever folder they are in.
    file=$(compgen -G "$ROOT/rules/*/$id/rule.toml")
    sed -i '' "s/^verified = \"pending\"\$/verified = \"$TRIAL\"/" "$file"
    grep '^verified = ' "$file"
  done
  prepare
}

# note_trial <tool and version>: what the rule gets as `verified`.
note_trial() {
  # One that could not be read would leave only the name of the tool.
  [[ $1 == *[0-9]* ]] || fail "no version of the tool: $1"
  TRIAL="$1, macOS $(sw_vers -productVersion), $(date +%F)"
}

# Builds the program with the rules as they are now, and gets the machine ready to measure.
prepare() {
  cargo build --release --quiet --manifest-path "$ROOT/Cargo.toml"
  # It writes tens of megabytes about the files of a trial, just while the free space is measured.
  sudo mdutil -a -i off > /dev/null
  mkdir -p "$WORK"
  printf '#!/bin/sh\n: > "%s"\nwhile [ ! -e "%s" ]; do sleep 0.2; done\n' \
    "$WORK/ready" "$WORK/release" > "$HOLD"
  chmod +x "$HOLD"
}

# The last line of a trial that proved everything. It holds what the rule gets as `verified`.
passed() {
  printf '\nVERIFIED %s = "%s"\n' "$1" "$TRIAL"
}

# Installs what Homebrew has today, as its list on these machines is some weeks old.
brew_install() {
  say "install $*"
  brew update --quiet
  brew install --quiet "$@"
}

# Runs a program that cannot reach the network.
offline() {
  /usr/bin/sandbox-exec -p '(version 1)(allow default)(deny network*)' "$@"
}

# --- What is on the disk ---

# One line for the kind, mode and name of every entry, with where a link leads, and one for the
# content of every file. Takes the arguments of `find`.
fingerprint() {
  {
    /usr/bin/find "$@" -exec /usr/bin/stat -f '%Sp %N %Y' {} +
    /usr/bin/find "$@" -type f -exec /usr/bin/shasum -a 256 {} +
  } | LC_ALL=C sort
}

# The folders of the cache that exist, one on each line.
folders() {
  local path
  for path in "${CACHE[@]}"; do
    compgen -G "$path" || true
  done
}

# A folder of the rule that is not there would not be tried.
all_folders_exist() {
  local path
  for path in "${CACHE[@]}"; do
    compgen -G "$path" > /dev/null || fail "nothing is there to be removed: $path"
  done
}

cache() {
  local IFS=$'\n'
  # shellcheck disable=SC2046 # One argument for each line.
  fingerprint $(folders)
}

around() {
  local path skip=(-false)
  for path in "${CACHE[@]}" ${REWRITTEN[@]+"${REWRITTEN[@]}"}; do
    skip+=(-o -path "$path")
  done
  fingerprint "${AROUND[@]}" \( "${skip[@]}" \) -prune -o
}

# The names of all files in the home folder, except for what CACHE names and what macOS removes.
names() {
  local path skip=(-false)
  for path in "${CACHE[@]}" "${MACOS[@]}"; do
    skip+=(-o -path "$path")
  done
  # A file can go while `find` reads its folder.
  { /usr/bin/find "$HOME" \( "${skip[@]}" \) -prune -o -print || true; } | LC_ALL=C sort
}

# only_what_may_go <before> <after>: proves that no other name is gone than those of GONE_TOO.
only_what_may_go() {
  local gone path others=0
  [ -s "$1" ] || fail "no names in the home folder were read"
  : > "$WORK/gone.too"
  while IFS= read -r gone; do
    # Of a folder that is gone only its own name is told.
    [ -e "${gone%/*}" ] || continue
    for path in ${GONE_TOO[@]+"${GONE_TOO[@]}"}; do
      # shellcheck disable=SC2053 # A pattern.
      [[ $gone != $path ]] || { echo "$gone" >> "$WORK/gone.too"; continue 2; }
    done
    echo "gone, and nothing says so: $gone"
    others=$((others + 1))
  done < <(LC_ALL=C comm -23 "$1" "$2")
  [ "$others" = 0 ] || fail "the cleaning removed what the rule does not name"
  echo "names in the home folder: $(($(wc -l < "$1"))) compared," \
    "gone as expected: $(($(wc -l < "$WORK/gone.too")))"
  sed -n 1,5p "$WORK/gone.too"
}

# same <before> <after> <what they are of>
same() {
  diff "$1" "$2" || fail "$3 changed"
  echo "$3: unchanged, $(wc -l < "$1" | tr -d ' ') lines compared"
}

is_emptied() {
  local IFS=$'\n' left=
  # shellcheck disable=SC2046 # One argument for each line.
  [ -z "$(folders)" ] || left=$(/usr/bin/find $(folders) -mindepth 1)
  [ -z "$left" ] || fail "still there: $left"
}

# The three below are called in `$(...)`, where bash goes on after a command that failed.
free_space() {
  local blocks
  blocks=$(/bin/df -k "$HOME" | awk 'NR == 2 { print $4 }') || return
  echo $((blocks * 1024))
}

# The free space, once ten looks in a row are within 1 MB of the first of them.
settled_free_space() {
  local first now moved same=0 looks=0
  /bin/sync
  first=$(free_space) || return
  while [ "$same" -lt 10 ]; do
    [ "$looks" -lt 240 ] || fail "the free space did not settle"
    sleep 0.5
    now=$(free_space) || return
    moved=$((now - first))
    looks=$((looks + 1))
    same=$((same + 1))
    [ "${moved#-}" -le 1000000 ] || { first=$now same=0; }
  done
  echo "$now"
}

# The most free space that is seen within ten seconds, as APFS gives some of it back late.
highest_free_space() {
  local most=0 now
  for _ in {1..20}; do
    now=$(free_space) || return
    [ "$now" -le "$most" ] || most=$now
    sleep 0.5
  done
  echo "$most"
}

# The files that macOS has made for its own services since START. They can explain why a trial
# is short, and count for nothing: one that replaces another costs nothing in the end.
made_by_macos() {
  echo "made by macOS meanwhile:"
  sudo find /private/var/{folders/zz,log,db} -type f -newerBm "$START" \
    -exec stat -f '%b blocks: %N' {} + 2> /dev/null || true
}

# told_by_desilt <bytes>: whether desilt has printed that the free space grew by so much. It cuts
# off what it prints: to whole megabytes, and from 1 GB on to tenths of one.
told_by_desilt() {
  awk -v needed="$1" '
    /^Free space grew by/ {
      unit = $6 == "GB" ? 1e9 : $6 == "MB" ? 1e6 : $6 == "KB" ? 1e3 : 1
      step = $6 == "GB" ? 1e8 : unit
      enough = int($5 * 10 + 0.5) * unit / 10 >= int(needed / step) * step
    }
    END { exit !enough }' "$WORK/cleaned"
}

# kept_promise <rule> [little|nothing]: proves that the last cleaning freed what was PROMISED, as
# measured here and as desilt says. Only of `little` and `nothing`, which are within the tolerance,
# desilt may tell no growth. A trial that is short because others wrote to the disk has to be started again.
kept_promise() {
  local needed=$((PROMISED - TOLERANCE))
  echo "SPACE $1: free before $BEFORE, highest after $AFTER, freed $((AFTER - BEFORE)), promised $PROMISED"
  if [ $((AFTER - BEFORE)) -ge "$needed" ]; then
    case ${2:-} in little | nothing) return ;; esac
    if told_by_desilt "$needed"; then return; fi
  fi
  made_by_macos
  fail "less was freed than promised"
}

# --- What desilt says ---

# What a scan says of a rule. Nothing when it does not show it.
item() {
  "$DESILT" scan --json | jq -c --arg id "$1" '.items[] | select(.id == $id)'
}

# Proves that a scan shows the rule and that nothing holds it. Notes what it promises, which is
# `null` when only a part of the cache goes.
is_offered() {
  local found
  found=$(item "$1")
  echo "scan: ${found:-does not show $1}"
  [ "$(jq -r '.hold.reason' <<< "$found")" = null ] || fail "$1 is not offered"
  PROMISED=$(jq -r '.at_least' <<< "$found")
}

# is_held <rule> <reason>: proves that a scan says so, and that a cleaning then removes nothing
# and does not end as if it had.
is_held() {
  local found code=0
  found=$(item "$1")
  echo "scan: ${found:-does not show $1}"
  [ "$(jq -r '.hold.reason' <<< "$found")" = "$2" ] || fail "$1 is not held as $2"
  cache > "$WORK/cache.before"
  "$DESILT" clean --only "$1" --yes --permanent || code=$?
  [ "$code" = 3 ] || fail "a cleaning of $1, which is held, ended with $code"
  cache > "$WORK/cache.after"
  same "$WORK/cache.before" "$WORK/cache.after" "the cache"
}

# --- While a tool runs ---

# held_while <rule> <name> <command>...: proves that the rule is held while the command runs,
# and is offered again once it has ended. The command has to start HOLD.
held_while() {
  local id=$1 name=$2
  shift 2
  say "$id while $name runs"
  start_waiting "$@"
  ps -axww -o pid=,ucomm=,args= > "$WORK/processes"
  grep -iF -- "$name" "$WORK/processes" | cut -c 1-300 || true
  is_held "$id" app_running
  release
  is_offered "$id"
}

# Starts a command that starts HOLD, and comes back when it has got that far.
start_waiting() {
  rm -f "$WORK/ready" "$WORK/release"
  "$@" > "$WORK/running.log" 2>&1 &
  JOB=$!
  wait_until_ready "$JOB"
}

# Lets the command of start_waiting go on, and waits until it has ended.
release() {
  : > "$WORK/release"
  # How it ends says nothing: some are stopped.
  wait "$JOB" || true
  grep "did not end" "$WORK/running.log" || true
  # What it has started may end a moment later.
  sleep 2
}

wait_until_ready() {
  local looks=0
  while [ ! -e "$WORK/ready" ]; do
    if ! kill -0 "$1" 2> /dev/null || [ "$looks" -ge 600 ]; then
      cat "$WORK/running.log"
      fail "the tool did not get as far as to wait"
    fi
    sleep 0.5
    looks=$((looks + 1))
  done
  # A program that `until_released` starts beside HOLD needs a moment.
  sleep 2
}

# Runs a program that does not end by itself, with its input open, and stops it.
until_released() {
  local program
  "$@" < <("$HOLD") &
  program=$!
  while [ ! -e "$WORK/release" ]; do sleep 0.2; done
  stop "$program"
  wait "$program"
}

# Asks a program to end, and ends it if it has not done so after ten seconds.
stop() {
  kill "$1"
  for _ in {1..50}; do
    kill -0 "$1" 2> /dev/null || return 0
    sleep 0.2
  done
  echo "$1 did not end when it was asked to"
  kill -KILL "$1"
}

# --- The removal ---

# Removes for good all that the rule names, and proves what is said of it.
clean_all() {
  local left
  remove "$1"
  [ "$PROMISED" -gt 0 ] || fail "$1 had no size"
  kept_promise "$1"
  left=$(item "$1")
  echo "scan afterwards: ${left:-does not show $1}"
  # A held one can have no size.
  left=$(jq -r '.at_least // 0' <<< "$left")
  [ $((${left:-0} * 20)) -le "$PROMISED" ] || fail "$1 is shown as before"
}

# Like clean_all, for a rule that keeps a part of its cache. It has no size, before or after.
clean_a_part() {
  remove "$1"
  [ "$PROMISED" = null ] || fail "$1 promises a size, though it keeps a part"
  echo "SPACE $1: free before $BEFORE, highest after $AFTER, freed $((AFTER - BEFORE)), promises none"
}

# remove <rule>...: cleans, and proves that it ended well, was logged and left the rest alone.
# Notes what the last of the rules PROMISED, and the free space BEFORE and AFTER.
remove() {
  local logged=0 code=0 only id
  only=$(IFS=,; echo "$*")
  say "clean --only $only --yes --permanent"
  all_folders_exist
  around > "$WORK/around.before"
  names > "$WORK/names.before"
  [ ! -e "$LOG" ] || logged=$(wc -l < "$LOG")
  # As late as can be: what a new file takes on the disk can shrink within minutes.
  for id in "$@"; do is_offered "$id"; done
  BEFORE=$(settled_free_space)
  : > "$START"
  "$DESILT" clean --only "$only" --yes --permanent | tee "$WORK/cleaned" || code=$?
  AFTER=$(highest_free_space)
  [ "$code" = 0 ] || fail "the cleaning ended with $code"
  # Shown before anything is compared: it tells whether desilt removed a file that is gone.
  tail -n +$((logged + 1)) "$LOG" | tee "$WORK/logged"
  names > "$WORK/names.after"
  only_what_may_go "$WORK/names.before" "$WORK/names.after"
  around > "$WORK/around.after"
  same "$WORK/around.before" "$WORK/around.after" "what lies around the cache"
  is_logged
}

# Every step of the last cleaning was logged when it began and when it was done.
is_logged() {
  local began finished
  began=$(jq -r 'select(.event == "started").path' "$WORK/logged")
  finished=$(jq -r 'select(.event == "finished" and .status == "done").path' "$WORK/logged")
  [ -n "$began" ] && [ "$began" = "$finished" ] || fail "the log does not have the cleaning"
}
