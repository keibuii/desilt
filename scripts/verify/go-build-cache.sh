#!/usr/bin/env bash
# Tries the rule `go-build-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects.sh"

CACHE=("$HOME/Library/Caches/go-build")
AROUND=("$HOME/go" "$HOME/Library/Application Support/go" "$APP")
REWRITTEN=("$GO_COUNTER")

brew_install go gopls golangci-lint
begin "Go $(version_in "$(go version)")" go-build-cache
make_go_module

is_offered go-build-cache
go_rule_is_held go-build-cache

clean_all go-build-cache
say "what Go leaves of its cache"
find "${CACHE[@]}" -type f
[ -z "$(find "${CACHE[@]}" -type f -path '*/[0-9a-f][0-9a-f]/*')" ] || fail "results are left"

say "the module after it"
offline ./trial
GOPROXY=off go_module_builds

say "with fuzzing inputs in the cache"
go test -fuzz FuzzName -fuzztime 20s .
find "$HOME/Library/Caches/go-build/fuzz" -type f | sed -n 1,5p
is_held go-build-cache precheck_failed
go clean -fuzzcache
is_offered go-build-cache

passed go-build-cache
