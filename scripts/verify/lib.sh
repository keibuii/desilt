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
# and may set REWRITTEN: single files in AROUND that the tool itself writes when it is asked.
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
  TRIAL="$1, macOS $(sw_vers -productVersion), $(date +%F)"
  shift
  local id
  for id in "$@"; do
    sed -i '' "s/^verified = \"pending\"\$/verified = \"$TRIAL\"/" "$ROOT/rules/macos/$id/rule.toml"
    grep '^verified = ' "$ROOT/rules/macos/$id/rule.toml"
  done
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

free_space() {
  local blocks
  blocks=$(/bin/df -k "$HOME" | awk 'NR == 2 { print $4 }')
  echo $((blocks * 1024))
}

# The free space, once ten looks in a row are within 1 MB of the first of them.
settled_free_space() {
  local first now moved same=0 looks=0
  /bin/sync
  first=$(free_space)
  while [ "$same" -lt 10 ]; do
    [ "$looks" -lt 240 ] || fail "the free space did not settle"
    sleep 0.5
    now=$(free_space)
    moved=$((now - first))
    looks=$((looks + 1))
    same=$((same + 1))
    [ "${moved#-}" -le 1000000 ] || { first=$now same=0; }
  done
  echo "$now"
}

# The bytes in all files that macOS has made for its own services since START, and which files.
# One of them is its list of applications: 11 MB at once, some minutes after the machine starts.
made_by_macos() {
  local files
  files=$(sudo find /private/var/{folders/zz,log,db} -type f -newerBm "$START" \
    -exec stat -f '%b blocks: %N' {} + 2> /dev/null || true)
  [ -z "$files" ] || printf 'made by macOS meanwhile:\n%s\n' "$files" >&2
  awk '{ sum += $1 * 512 } END { print sum + 0 }' <<< "$files"
}

# The most free space that is seen within ten seconds. APFS gives some of it back late, and what
# others write meanwhile would hide it. What others remove makes this a little too high.
most_free_space() {
  local most now
  most=$(($(made_by_macos) + $(free_space)))
  for _ in {1..20}; do
    sleep 0.5
    now=$(free_space)
    [ "$now" -le "$most" ] || most=$now
  done
  echo "$most"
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
  local id=$1 name=$2 job
  shift 2
  say "$id while $name runs"
  rm -f "$WORK/ready" "$WORK/release"
  "$@" > "$WORK/running.log" 2>&1 &
  job=$!
  wait_until_ready "$job"
  # shellcheck disable=SC2009 # `pgrep` does not show how a program was run.
  ps -axww -o pid=,ucomm=,args= | grep -iF -- "$name" | grep -v 'grep' | cut -c 1-300 || true
  is_held "$id" app_running
  : > "$WORK/release"
  # How it ends says nothing: some are stopped.
  wait "$job" || true
  grep "did not end" "$WORK/running.log" || true
  # What it has started may end a moment later.
  sleep 2
  is_offered "$id"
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

# Removes for good all that the rules name, and proves what is said of it.
clean_all() {
  local left promised
  is_offered "$1"
  promised=$PROMISED
  [ "$promised" -gt 0 ] || fail "$1 has no size"
  remove "$1"
  echo "SPACE $1: promised at least $promised, freed $FREED"
  [ "$FREED" -ge $((promised - TOLERANCE)) ] || fail "less was freed than promised"
  left=$(item "$1")
  echo "scan afterwards: ${left:-does not show $1}"
  # A held one can have no size.
  left=$(jq -r '.at_least // 0' <<< "$left")
  [ $((${left:-0} * 20)) -le "$promised" ] || fail "$1 is shown as before"
}

# Like clean_all, for a rule that keeps a part of its cache. It has no size, before or after.
clean_a_part() {
  is_offered "$1"
  [ "$PROMISED" = null ] || fail "$1 promises a size, though it keeps a part"
  remove "$1"
  echo "SPACE $1: promises none, freed $FREED"
}

# remove <rule>...: cleans, and proves that it ended well, was logged and left the rest alone.
remove() {
  local before logged=0 code=0 only
  only=$(IFS=,; echo "$*")
  say "clean --only $only --yes --permanent"
  around > "$WORK/around.before"
  [ ! -e "$LOG" ] || logged=$(wc -l < "$LOG")
  before=$(settled_free_space)
  : > "$START"
  "$DESILT" clean --only "$only" --yes --permanent || code=$?
  [ "$code" = 0 ] || fail "the cleaning ended with $code"
  FREED=$(($(most_free_space) - before))
  around > "$WORK/around.after"
  same "$WORK/around.before" "$WORK/around.after" "what lies around the cache"
  tail -n +$((logged + 1)) "$LOG" | tee "$WORK/logged"
  is_logged
}

# Every step of the last cleaning was logged when it began and when it was done.
is_logged() {
  local began finished
  began=$(jq -r 'select(.event == "started").path' "$WORK/logged")
  finished=$(jq -r 'select(.event == "finished" and .status == "done").path' "$WORK/logged")
  [ -n "$began" ] && [ "$began" = "$finished" ] || fail "the log does not have the cleaning"
}
