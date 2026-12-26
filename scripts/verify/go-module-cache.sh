#!/usr/bin/env bash
# Tries the rule `go-module-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects.sh"

CACHE=("$HOME/go/pkg/mod")
AROUND=("$HOME/go" "$HOME/Library/Caches/go-build" "$HOME/Library/Application Support/go" "$APP")
REWRITTEN=("$GO_COUNTER")

brew_install go gopls golangci-lint
begin "Go $(version_in "$(go version)")" go-module-cache
make_go_module
# A program that Go installed lies beside the cache, in `~/go/bin`.
go install golang.org/x/text/cmd/gotext@latest

is_offered go-module-cache
go_rule_is_held go-module-cache

clean_all go-module-cache
is_emptied

say "the module after it"
offline ./trial
[ -x "$HOME/go/bin/gotext" ] || fail "an installed program is gone"
go_module_builds

passed go-module-cache
