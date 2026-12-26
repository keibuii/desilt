#!/usr/bin/env bash
# The small projects that two trials share, each made in APP.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

# One crate from the registry and one from Git, a program that is installed beside the caches,
# and settings with a made-up token.
make_cargo_project() {
  say "make a project with a crate from the registry and one from Git"
  printf '[net]\nretry = 3\n' > "$HOME/.cargo/config.toml"
  printf '[registry]\ntoken = "made-up"\n' > "$HOME/.cargo/credentials.toml"
  mkdir -p "$APP/src"
  cd "$APP"
  cat > Cargo.toml <<'END'
[package]
name = "trial"
version = "0.1.0"
edition = "2024"

[dependencies]
semver = "1"
regex = { git = "https://github.com/rust-lang/regex" }
END
  cat > src/main.rs <<'END'
fn main() {
    let version = semver::Version::new(1, 2, 3).to_string();
    let numbers = regex::Regex::new("[0-9]+").unwrap();
    println!("{} numbers in {version}", numbers.find_iter(&version).count());
}
END
  cargo_project_builds
  cargo install --quiet --debug --offline --path .
  ls -A "$HOME/.cargo" "$HOME/.cargo/bin"
}

# shellcheck disable=SC2120 # A trial passes `--offline`.
cargo_project_builds() {
  cargo build "$@"
  cargo_program_works ./target/debug/trial
}

# cargo_program_works <command>...
cargo_program_works() {
  [ "$("$@")" = "3 numbers in 1.2.3" ] || fail "$* does not work"
}

# What was built goes on working. Another build needs a network, as both rules say in `cost`:
# Cargo reads the sources of what a project uses also when nothing of it has changed.
cargo_project_works_after_it() {
  say "the project after it"
  cargo_program_works offline ./target/debug/trial
  cargo_program_works offline "$HOME/.cargo/bin/trial"
  if cargo build --offline; then fail "a build works offline, so \`cost\` says too much"; fi
  rm -r target
  cargo_project_builds
}

# Cargo runs until the program that it was told to run the tests with has ended.
cargo_tests() {
  CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER=$HOLD cargo test --offline
}

# Go counts there how often each of its commands is used, also when it cleans.
# shellcheck disable=SC2034 # lib.sh uses it.
GO_COUNTER="$HOME/Library/Application Support/go/telemetry/local/go@go*.count"

# One dependency, a test, and a fuzz test with something to find.
make_go_module() {
  say "make a module with one dependency"
  mkdir -p "$APP"
  cd "$APP"
  go mod init example.com/trial
  cat > main.go <<'END'
package main

import (
	"fmt"

	"golang.org/x/text/language"
	"golang.org/x/text/language/display"
)

func name(tag string) string {
	return display.English.Languages().Name(language.Make(tag))
}

func main() {
	fmt.Println(name("vi"))
}
END
  cat > main_test.go <<'END'
package main

import "testing"

func TestName(t *testing.T) {
	if name("vi") != "Vietnamese" {
		t.Fatal(name("vi"))
	}
}

func FuzzName(f *testing.F) {
	f.Add("en")
	f.Fuzz(func(t *testing.T, tag string) { name(tag) })
}
END
  go mod tidy
  go_module_builds
}

go_module_builds() {
  go build -o trial .
  [ "$(./trial)" = Vietnamese ] || fail "the program does not work"
  go test .
}

# While each of the programs runs that both rules for Go name.
go_rule_is_held() {
  held_while "$1" go go run -exec "$HOLD" .
  held_while "$1" gopls until_released gopls
  held_while "$1" golangci-lint until_released golangci-lint fmt --stdin
}

# A project with a package that is downloaded and one that is built, a tool that is installed,
# one that is only run, and a script that names what it needs. And settings of the user.
make_uv_projects() {
  say "make a project, a tool and a script"
  mkdir -p "$HOME/.config/uv" "$WORK"
  echo 'link-mode = "clone"' > "$HOME/.config/uv/uv.toml"
  uv init --bare "$APP"
  cd "$APP"
  # docopt is published as source only.
  uv add babel docopt
  # What the environment has shares its blocks with the cache. Ruff stays in the cache alone, so
  # that removing it frees something.
  uv add ruff
  uv remove ruff
  uv tool install pycowsay
  cat > "$WORK/script.py" <<'END'
# /// script
# dependencies = ["humanize"]
# ///
import humanize

print(humanize.intcomma(1234567))
END
  uv_tool_and_script_run
}

uv_tool_and_script_run() {
  uvx --from cowsay cowsay -t trial
  [ "$(uv run "$WORK/script.py")" = 1,234,567 ] || fail "the script does not work"
}

# What was installed works without a network and without the cache. The code of docopt is old,
# and Python warns about it.
export PYTHONWARNINGS=ignore::SyntaxWarning
uv_installs_work_offline() {
  offline .venv/bin/python -c 'import babel, docopt; print(babel.Locale("vi").english_name)'
  offline uv run --offline python -c 'import babel, docopt'
  offline "$HOME/.local/bin/pycowsay" trial
}

# All that uv leaves of its cache is the file that marks it and the one that locks it.
uv_cache_is_empty() {
  local left
  left=$(find "$HOME/.cache/uv" -type f ! -name CACHEDIR.TAG ! -name .lock)
  [ -z "$left" ] || fail "still there: $left"
}

uv_rule_is_held() {
  held_while "$1" uv uv run "$HOLD"
  held_while "$1" uvx uvx --from cowsay "$HOLD"
  say "$1 with links into the cache"
  UV_LINK_MODE=symlink is_held "$1" precheck_failed
}
