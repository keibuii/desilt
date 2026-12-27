#!/usr/bin/env bash
# Tries the rule `next-build`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/node-lib.sh"

RULE=next-build
CACHE=("$APP/.next")
export NEXT_TELEMETRY_DISABLED=1

# make_site <folder>: an application with one page.
make_site() {
  mkdir -p "$1/app"
  cat > "$1/package.json" <<END
{
  "name": "${1##*/}",
  "version": "1.0.0",
  "private": true,
  "scripts": { "hold": "$HOLD" },
  "dependencies": { "next": "16", "react": "19", "react-dom": "19" }
}
END
  echo 'export default ({ children }) => <html><body>{children}</body></html>;' > "$1/app/layout.js"
  echo 'export default () => <p>it works</p>;' > "$1/app/page.js"
}

# serving <function> <command>...: runs a server of Next.js, calls the function once the page is
# there, and stops the server.
serving() {
  local then=$1 port=$((20000 + RANDOM % 10000)) looks=0 server
  shift
  "$@" --port "$port" &
  server=$!
  until grep -q "it works" < <(curl --fail --silent "http://localhost:$port" || true); do
    kill -0 "$server" 2> /dev/null || fail "the server has ended"
    [ "$looks" -lt 120 ] || fail "the server does not answer"
    sleep 0.5
    looks=$((looks + 1))
  done
  "$then"
  stop "$server"
  wait "$server" || true
}

# What was built is what `next start` runs. It builds nothing.
works() {
  cd "$APP"
  serving true node_modules/.bin/next start
}

server_waits() {
  serving wait_when_written "$@"
}

# Next.js goes on writing for a while after a page is there, and a trial compares what is there.
wait_when_written() {
  local looks=0
  until written > "$WORK/written.before"; sleep 3; written > "$WORK/written.after"
    cmp -s "$WORK/written.before" "$WORK/written.after"; do
    [ "$looks" -lt 20 ] || fail "Next.js does not stop writing"
    looks=$((looks + 1))
  done
  "$HOLD"
}

written() {
  fingerprint . \( -name node_modules -o -name .git \) -prune -o 2> /dev/null
}

develop() {
  serving true node_modules/.bin/next dev
}

every_kind_of_build() {
  cd "$COPY"
  say "next build"
  rm -rf .next
  npx next build
  shows offered "$COPY/.next"
  say "and then next dev"
  develop
  shows offered "$COPY/.next"
  say "next dev"
  rm -rf .next
  develop
  shows offered "$COPY/.next"
  tell_first_level "$COPY/.next/dev"
  say "and then next build"
  npx next build
  shows offered "$COPY/.next"
}

made_by_somebody() {
  say "a folder of that name with something else in it"
  make_site "$CODE/own"
  mkdir "$CODE/own/.next"
  echo "Dear friend" > "$CODE/own/.next/letter.txt"
  shows no_mark "$CODE/own/.next"
  removes_nothing "$CODE/own"
}

# The dev server of one application, started at the top, works in all of the repository. The
# `node_modules` there is held for that alone only when the way of npm is unlocked as well.
in_a_monorepo() {
  local root=$CODE/monorepo
  say "a monorepo"
  unlock_way node-modules file=package-lock.json mark=.package-lock.json
  prepare
  make_site "$root/apps/shop"
  cd "$root"
  echo '{ "name": "monorepo", "private": true, "workspaces": ["apps/*"] }' > package.json
  printf '%s\n' node_modules/ .next/ > .gitignore
  git init --quiet
  npm install
  (cd apps/shop && npx next build)
  shows offered "$root/apps/shop/.next"
  shows offered "$root/node_modules"
  start_in "$root" next-server server_waits node_modules/.bin/next dev apps/shop
  shows project_in_use "$root/apps/shop/.next"
  # The command itself leads into this one.
  shows in_use "$root/node_modules"
  removes_nothing "$root" next-build,node-modules
  release
  shows offered "$root/apps/shop/.next"
  shows offered "$root/node_modules"
}

say "make an application, build it, and run it with next dev"
make_site "$APP"
cd "$APP"
npm install
begin_rule "Next.js $(node -p 'require("next/package.json").version')"
cd "$APP"
npx next build
develop
works
keep_in_git node_modules/ .next/
copy_to "$BESIDE"

through_the_trash
echo "SIZES of app/.next: promised $PROMISED, du $(taken)"
for_good
made_again

is_held_by_git
# The server writes this name over its arguments.
held_in_while "$APP" project_in_use next-server server_waits node_modules/.bin/next start
held_in_while "$APP" project_in_use next-server server_waits node_modules/.bin/next dev
held_in_while "$APP" project_in_use npm npm run hold
npm install --global pnpm@12
# Without this it installs the packages again by itself, as npm has put them there.
held_in_while "$APP" project_in_use pnpm pnpm --config.verify-deps-before-run=false run hold
held_in_while "$APP" project_in_use yarn yarn_script_waits
install_bun
held_in_while "$APP" project_in_use bun bun run hold
held_in_while "$APP" project_in_use bun.exe "$BUN_OF_NPM" run hold
brew_install deno
held_in_while "$APP" project_in_use deno deno task hold
held_in_while "$APP" in_use tail until_released tail -f "$APP/.next/BUILD_ID"
offered_while_beside next-server server_waits node_modules/.bin/next dev

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use next-server server_waits node_modules/.bin/next start

runs_nothing_of_the_repository
every_kind_of_build
made_by_somebody
in_a_monorepo

passed "$RULE"
