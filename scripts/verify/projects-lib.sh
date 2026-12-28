#!/usr/bin/env bash
# What the trials of the rules about build folders share, on top of lib.sh.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

# A trial sets:
#   RULE   the id of the rule
#   CACHE  the build folders in APP that have to go, each written out
#   works  a function that proves that what was built works, without building anything
# One of installed packages also sets:
#   STORE  what its tool keeps for all projects, and what the packages lead to outside of theirs
CODE=$WORK/code
# The project that is cleaned, in a repository of its own.
APP=$CODE/app
# Another project of the same tool.
BESIDE=$CODE/beside
# The project once more, outside of Git.
# shellcheck disable=SC2034 # The trials use it.
COPY=$CODE/copy
AROUND=("$CODE")
# How many seconds longer a scan may take when the settings of a repository name a program.
SLOWER=5

# Unlocks the one way that RULE knows to make a folder again.
begin_rule() {
  local ways
  ways=$(grep -c '^\[\[again\]\]' "$ROOT/rules/projects/$RULE/rule.toml")
  [ "$ways" = 1 ] || fail "$RULE knows $ways ways to make a folder again, and one is tried"
  begin "$1" "$RULE"
}

# begin_way <tool and version> <key>=<value>...: unlocks one way of RULE, and builds the program.
begin_way() {
  note_trial "$1"
  unlock_way "$RULE" "${@:2}"
  prepare
}

# unlock_way <rule> <key>=<value>...: unlocks the one way of the rule that has exactly these of
# `file`, `folder` and `mark`. Every other way of it is pending afterwards, whatever it was, so
# that none of them can stand in.
unlock_way() {
  local known=$ROOT/rules/projects/$1/rule.toml
  mkdir -p "$WORK"
  awk -v wanted="${*:2}" -v trial="$TRIAL" '
    BEGIN {
      value["file"] = value["folder"] = value["mark"] = ""
      count = split(wanted, pairs, " ")
      for (at = 1; at <= count; at++) {
        cut = index(pairs[at], "=")
        value[substr(pairs[at], 1, cut - 1)] = substr(pairs[at], cut + 1)
      }
    }
    function flush(  one, key, line) {
      one = index(way, "[[again]]\n") == 1
      for (key in value) {
        line = "\n" key " = " (value[key] == "" ? "" : "\"" value[key] "\"\n")
        if ((index(way, line) > 0) != (value[key] != "")) one = 0
      }
      sub(/\nverified = "[^"]*"\n/, "\nverified = \"" (one ? trial : "pending") "\"\n", way)
      printf "%s", way
      found += one
      way = ""
    }
    /^\[\[again\]\]$/ { flush() }
    { way = way $0 "\n" }
    END { flush(); exit found != 1 }' "$known" > "$WORK/rule.toml" ||
    fail "not one way of $*"
  cp "$WORK/rule.toml" "$known"
  grep -E '^(command|file|folder|mark|verified) = ' "$known"
}

# keep_in_git <pattern>...: puts APP into a repository that ignores these.
keep_in_git() {
  cd "$APP"
  git init --quiet
  git config user.name trial
  git config user.email trial@example.com
  printf '%s\n' "$@" > .gitignore
  git add .
  git commit --quiet --message start
}

# Copies APP with all that was built in it, but not its repository.
copy_to() {
  cp -R "$APP" "$1"
  rm -rf "$1/.git"
}

# --- What desilt says ---

# What a scan says of one build folder. Nothing when it does not find it. `jq` is told the path,
# and desilt takes a program that was for one that uses the folder: so one runs after the other.
# In `$(...)` bash goes on after a command that failed, so a scan that did has to be told. One that
# printed nothing at all is an error of `input`.
build_folder() {
  "$DESILT" scan --projects "$CODE" --json > "$WORK/scan.json" || return
  jq -cn --arg path "$1" 'input.projects[] | select(.path == $path)' "$WORK/scan.json"
}

# Notes the build folders of a project in FOLDERS. They lie in it as those of APP do.
folders_of() {
  local folder
  FOLDERS=()
  for folder in "${CACHE[@]}"; do FOLDERS+=("$1${folder#"$APP"}"); done
}

# is_offered_in <project>: proves that a scan offers its build folders. Notes what they promise
# together, and the command that makes them again.
is_offered_in() {
  local folder found said in_git=false
  [ ! -e "$1/.git" ] || in_git=true
  PROMISED=0
  folders_of "$1"
  for folder in "${FOLDERS[@]}"; do
    found=$(build_folder "$folder")
    echo "scan: ${found:-does not find $folder}"
    said=$(jq -r '"\(.id) \(.hold.reason) \(.in_git)"' <<< "$found")
    [ "$said" = "$RULE null $in_git" ] || fail "$folder is not offered"
    PROMISED=$((PROMISED + $(jq '.at_least' <<< "$found")))
    AGAIN=$(jq -r '.make_again' <<< "$found")
  done
}

# is_held_in <project> <reason>: proves that a scan says so of each of its build folders, and that
# a cleaning of the project then changes nothing in all of it, nor in the Trash.
is_held_in() {
  local folder found
  folders_of "$1"
  for folder in "${FOLDERS[@]}"; do
    found=$(build_folder "$folder")
    echo "scan: ${found:-does not find $folder}"
    [ "$(jq -r '"\(.id) \(.hold.reason)"' <<< "$found")" = "$RULE $2" ] ||
      fail "$folder is not held as $2"
  done
  removes_nothing "$1"
}

# removes_nothing <project> [rule,...]: proves that a cleaning of all that RULE, or these rules, find
# in the project changes nothing in all of it, nor in the Trash.
removes_nothing() {
  fingerprint "$1" > "$WORK/held.before"
  in_trash > "$WORK/trash.before"
  "$DESILT" clean --projects "$1" --only "${2:-$RULE}" --yes ||
    fail "a cleaning with nothing to remove ended with $?"
  fingerprint "$1" > "$WORK/held.after"
  in_trash > "$WORK/trash.after"
  same "$WORK/held.before" "$WORK/held.after" "the project with what is held"
  same "$WORK/trash.before" "$WORK/trash.after" "the Trash"
}

# shows <offered, not_found or the reason of a hold> <folder>: prints what the tool made right in
# the folder, and proves what a scan says of it. Leaves in FOUND all that the scan says.
shows() {
  local said
  tell_first_level "$2"
  FOUND=$(build_folder "$2")
  echo "scan: ${FOUND:-does not find it}"
  said=$(jq -r '.hold.reason // "offered"' <<< "$FOUND")
  [ "${said:-not_found}" = "$1" ] || fail "a scan says ${said:-not_found} and not $1"
}

# A `/` follows the name of a folder. Fails when there is no such folder.
tell_first_level() {
  local names
  names=$(/bin/ls -Ap "$1" | tr '\n' ' ')
  echo "FIRST LEVEL of ${1#"$CODE/"}: $names"
}

# --- The removal ---

# What is in the Trash, without the file in which macOS notes where each item was.
in_trash() {
  /bin/ls -A "$HOME/.Trash" | { grep -vxF .DS_Store || true; } | LC_ALL=C sort
}

# cleans <operation in the log> <argument>...: removes the build folders of APP, and proves that
# each is gone whole and was logged.
cleans() {
  local operation=$1 logged=0
  shift
  [ ! -e "$LOG" ] || logged=$(wc -l < "$LOG")
  "$DESILT" clean --projects "$APP" --only "$RULE" --yes "$@" | tee "$WORK/cleaned"
  tail -n +$((logged + 1)) "$LOG" | tee "$WORK/logged"
  [ -z "$(folders)" ] || fail "still there: $(folders)"
  is_logged_as "$operation"
}

# The last cleaning is in the log with every folder, what was done to it and what was promised.
is_logged_as() {
  local began promised
  began=$(jq -r --arg rule "$RULE" --arg operation "$1" 'select(.event == "started"
    and .rule == $rule and .operation == $operation).path' "$WORK/logged" | LC_ALL=C sort)
  [ "$began" = "$(printf '%s\n' "${CACHE[@]}" | LC_ALL=C sort)" ] ||
    fail "the log does not have each folder as $1"
  promised=$(jq -s 'map(select(.event == "started").at_least) | add' "$WORK/logged")
  [ "$promised" = "$PROMISED" ] || fail "the log promises $promised, and the scan $PROMISED"
  is_logged
}

app_is_offered() {
  is_offered_in "$APP"
}

# through_the_trash [command]: moves what CACHE names into the Trash, each as one item, and takes it
# out again. The command proves that a scan offers just that, and notes what is PROMISED.
through_the_trash() {
  local at
  say "clean --only $RULE --yes, and back"
  "${1:-app_is_offered}"
  cache > "$WORK/cache.before"
  around > "$WORK/around.before"
  for at in "${!CACHE[@]}"; do content_of "${CACHE[at]}" > "$WORK/content.$at"; done
  in_trash > "$WORK/trash.before"
  cleans trash
  in_trash > "$WORK/trash.after"
  LC_ALL=C comm -13 "$WORK/trash.before" "$WORK/trash.after" | tee "$WORK/trash.new"
  [ "$(wc -l < "$WORK/trash.new")" -eq "${#CACHE[@]}" ] || fail "not one item for each folder"
  put_back
  cache > "$WORK/cache.after"
  around > "$WORK/around.after"
  same "$WORK/cache.before" "$WORK/cache.after" "what was put back"
  same "$WORK/around.before" "$WORK/around.after" "what lies around it"
  works
}

# The fingerprint of a folder, wherever it lies.
content_of() {
  (cd "$1" && fingerprint .)
}

# All of them can be called `target` in the Trash, so each is looked for where the log says it lies.
# What is there has to be what was removed.
put_back() {
  local item at
  for at in "${!CACHE[@]}"; do
    item=$(moved_to "${CACHE[at]}")
    [ "${item%/*}" = "$HOME/.Trash" ] && grep -qxF "${item##*/}" "$WORK/trash.new" ||
      fail "the log says that ${CACHE[at]} lies in $item, which is nothing new in the Trash"
    content_of "$item" > "$WORK/content"
    same "$WORK/content.$at" "$WORK/content" "what the log says is ${CACHE[at]}"
    mv -v "$item" "${CACHE[at]}"
  done
}

# Where a folder lies in the Trash, by what the last cleaning wrote into the log.
moved_to() {
  jq -r --arg path "$1" 'select(.event == "finished" and .path == $path).moved_to' "$WORK/logged"
}

# for_good [enough|little|nothing] [command]: removes the build folders for good, and proves that
# they gave what was promised and that nothing else is gone or changed. `little` is for a tool that
# shares its files with other projects, so that desilt promises next to nothing on purpose, and
# `nothing` for one that shares all of them. The command is as for through_the_trash.
for_good() {
  say "clean --only $RULE --yes --permanent"
  around > "$WORK/around.before"
  names > "$WORK/names.before"
  # As late as can be, as in lib.sh.
  "${2:-app_is_offered}"
  "promises_${1:-enough}"
  BEFORE=$(settled_free_space)
  : > "$START"
  cleans delete --permanent
  AFTER=$(highest_free_space)
  names > "$WORK/names.after"
  only_what_may_go "$WORK/names.before" "$WORK/names.after"
  around > "$WORK/around.after"
  same "$WORK/around.before" "$WORK/around.after" "what lies around it"
  kept_promise "$RULE" "${1:-enough}"
  if (works) > /dev/null 2>&1; then fail "\`works\` does not look at what was built"; fi
}

promises_enough() {
  [ "$PROMISED" -gt $((5 * TOLERANCE)) ] || fail "$PROMISED bytes are too few to prove anything"
}

# Runs what the rule says, as it says it.
made_again() {
  say "made again with: $AGAIN"
  cd "$APP"
  bash -c "$AGAIN"
  all_folders_exist
  works
  is_offered_in "$APP"
}

# is_removed_and_made_again [little|nothing]: all that a trial proves of a way in APP.
is_removed_and_made_again() {
  through_the_trash
  echo "SIZES of ${CACHE[0]#"$CODE/"}: promised $PROMISED, du $(taken)"
  leaves_the_store for_good "${1:-enough}"
  made_again
}

# leaves_the_store <command>...: proves that STORE is the same after it.
leaves_the_store() {
  fingerprint "${STORE[@]}" > "$WORK/store.before"
  "$@"
  fingerprint "${STORE[@]}" > "$WORK/store.after"
  same "$WORK/store.before" "$WORK/store.after" "what lies outside of all projects (${STORE[*]})"
}

# What the folders take by themselves, as if they shared nothing.
taken() {
  local kilobytes
  kilobytes=$(du -skc "${CACHE[@]}" | tail -1 | cut -f 1) || return
  echo $((kilobytes * 1024))
}

# For for_good, as `little` and `nothing` say.
promises_little() {
  promises_what_is_private
  [ "$PROMISED" -gt 0 ] || fail "nothing is promised, though the tool also makes files of its own"
}

promises_nothing() {
  promises_what_is_private
  [ "$PROMISED" -eq 0 ] || fail "$PROMISED bytes are promised, though every file is shared"
}

# Where the tool clones each file from its store, removing the clone gives next to nothing back,
# however large it looks, and desilt has to say so. How much became free is too coarse to show that
# it was no more, so the file system is asked what each file has for itself.
promises_what_is_private() {
  local taken private
  taken=$(taken)
  private=$(private_size "${CACHE[@]}")
  echo "the files have $private bytes for themselves, of $taken"
  head -c 1000000 /dev/urandom > "$WORK/own"
  [ "$(private_size "$WORK/own")" -ge 1000000 ] || fail "what a file has for itself is not read"
  [ "$private" -lt $((TOLERANCE / 4)) ] || fail "$private bytes would come back"
  [ "$taken" -gt $((5 * TOLERANCE)) ] || fail "$taken bytes are too few to prove anything"
  [ "$PROMISED" -eq "$private" ] || fail "$PROMISED bytes are promised, and $private would come back"
}

# private_size <path>...: ATTR_CMNEXT_PRIVATESIZE of all files, the bytes that no clone shares.
private_size() {
  /usr/bin/perl -MFile::Find -we '
    my $sum = 0;
    find({ no_chdir => 1, wanted => sub {
      my ($asked, $told) = (pack("S2L5", 5, 0, 0, 0, 0, 0, 8), "\0" x 12);
      syscall(220, $_, $asked, $told, 12, 0x21) == 0 or die "$_: $!\n"; # getattrlist
      $sum += unpack("x4q", $told);
    } }, @ARGV);
    print "$sum\n";' "$@"
}

# comes_back <project>: removes its build folders for good, and makes them again with what the scan
# said.
comes_back() {
  is_removed "$1"
  is_made_again "$1"
}

# is_removed <project>: removes its build folders for good, and proves that nothing else in any
# project is gone or changed.
is_removed() {
  local folder
  is_offered_in "$1"
  all_but_folders > "$WORK/others.before"
  "$DESILT" clean --projects "$1" --only "$RULE" --yes --permanent
  for folder in "${FOLDERS[@]}"; do [ ! -e "$folder" ] || fail "still there: $folder"; done
  all_but_folders > "$WORK/others.after"
  same "$WORK/others.before" "$WORK/others.after" "everything else in all projects, and the Trash"
}

# is_made_again <project>: runs there what the scan said before the removal.
is_made_again() {
  say "made again with: $AGAIN"
  cd "$1"
  bash -c "$AGAIN"
  is_offered_in "$1"
}

all_but_folders() {
  local folder skip=(-false)
  for folder in "${FOLDERS[@]}"; do skip+=(-o -path "$folder"); done
  fingerprint "$CODE" \( "${skip[@]}" \) -prune -o
  in_trash
}

# --- What holds a folder ---

# Each of three things in the build folders of APP is enough.
is_held_for_its_content() {
  is_held_by_git
  is_held_for_a_foreign_folder
}

is_held_by_git() {
  is_held_when_committed
  is_held_when_not_ignored
}

is_held_when_committed() {
  local folder
  cd "$APP"
  say "a file in it is committed"
  for folder in "${CACHE[@]}"; do
    git add --force "$(find "$folder" -type f -print -quit)"
  done
  git commit --quiet --message "something that was built"
  is_held_in "$APP" seen_by_git
  git reset --quiet HEAD~1
  is_offered_in "$APP"
}

is_held_when_not_ignored() {
  cd "$APP"
  say "Git does not ignore it"
  mv .gitignore "$WORK/gitignore"
  is_held_in "$APP" seen_by_git
  mv "$WORK/gitignore" .gitignore
  is_offered_in "$APP"
}

is_held_for_a_foreign_folder() {
  local folder
  say "a folder in it is somebody's own"
  for folder in "${CACHE[@]}"; do
    mkdir "$folder/samples"
    echo measured > "$folder/samples/x"
  done
  is_held_in "$APP" foreign_entry
  for folder in "${CACHE[@]}"; do rm -r "$folder/samples"; done
  is_offered_in "$APP"
}

# is_held_without <file>: one in the folder around a project can be of anything.
is_held_without() {
  say "$1 is only in the folder around the project"
  mv "$APP/$1" "$CODE/$1"
  is_held_in "$APP" no_record
  mv "$CODE/$1" "$APP/$1"
  is_offered_in "$APP"
}

# Every program of this user whose current folder is in a project, with the name that macOS has
# for it and how it was started.
programs_in() {
  local pid
  { lsof -a -u "$USER" -d cwd -F pn 2> /dev/null || true; } | awk -v project="$1" '
    /^p/ { pid = substr($0, 2) }
    /^n/ && index(substr($0, 2) "/", project "/") == 1 { print pid }' |
    while IFS= read -r pid; do
      # One of them can have ended.
      ps -ww -o ucomm=,args= -p "$pid" | cut -c 1-300 || true
    done
}

# start_in <project> <name> <command>...: starts a tool in a project as people do. The command has
# to start HOLD. Fails unless a program of that name, or a script, then works there. Leaves the
# current folder outside of all projects, so that what is listed is not the trial itself.
start_in() {
  local project=$1 name=$2
  shift 2
  cd "$project"
  start_waiting "$@"
  cd "$WORK"
  programs_in "$project" | tee "$WORK/programs"
  grep -qE "(^|[ /])$name( |\$)" "$WORK/programs" || fail "no \`$name\` works in $project"
}

# held_in_while <project> <reason> <name> <command>...
held_in_while() {
  held_from "$1" "$@"
}

# held_from <folder> <project> <reason> <name> <command>...: the command starts in that folder,
# which can be the one around the project.
held_from() {
  local folder=$1 project=$2 reason=$3 name=$4
  shift 4
  say "$RULE of ${project##*/} while \`$name\` works in ${folder##*/}"
  start_in "$folder" "$name" "$@"
  is_held_in "$project" "$reason"
  release
  is_offered_in "$project"
}

# offered_while_beside <name> <command>...: the same tool in another project holds nothing here.
offered_while_beside() {
  say "$RULE while \`$1\` works in another project"
  start_in "$BESIDE" "$@"
  is_offered_in "$APP"
  release
}

# The settings of a repository can name a program that Git runs to learn what has changed. The
# sandbox lets it leave no trace, so only the time tells whether desilt had Git run it.
runs_nothing_of_the_repository() {
  local without
  say "a repository whose settings name a program"
  printf '#!/bin/sh\ndate > "%s"\nsleep 60\n' "$WORK/monitored" > "$WORK/monitor"
  chmod +x "$WORK/monitor"
  cd "$APP"
  SECONDS=0
  is_offered_in "$APP"
  without=$SECONDS
  git config core.fsmonitor "$WORK/monitor"
  git_runs_the_monitor
  SECONDS=0
  is_offered_in "$APP"
  echo "a scan took $without s without the program, and $SECONDS s with it"
  [ "$SECONDS" -le $((without + SLOWER)) ] || fail "the scan waited for the program"
  git config --unset core.fsmonitor
}

# Without this, the time would prove nothing.
git_runs_the_monitor() {
  local looks=0
  git status > /dev/null 2>&1 &
  while [ ! -e "$WORK/monitored" ]; do
    [ "$looks" -lt 50 ] || fail "Git itself does not run the program"
    sleep 0.2
    looks=$((looks + 1))
  done
  echo "Git itself ran the program: $(cat "$WORK/monitored")"
  # Git may ask it a second time, in another way.
  kill "$!" 2> /dev/null || true
  wait "$!" 2> /dev/null || true
  pkill -f "$WORK/monitor"
}
