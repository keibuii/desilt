#!/usr/bin/env bash
# Tries the rule `cargo-target`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects-lib.sh"

RULE=cargo-target
CACHE=("$APP/target")

# Two dependencies, tests of both kinds, and a profile of the project's own.
make_project() {
  say "make a project with two crates from the registry"
  mkdir -p "$APP/src" "$APP/tests"
  cd "$APP"
  cat > Cargo.toml <<'END'
[package]
name = "trial"
version = "0.1.0"
edition = "2024"
description = "Tries a rule"
license = "MIT"

[dependencies]
regex = "1"
serde_json = "1"

[profile.quick]
inherits = "dev"
END
  cat > src/lib.rs <<'END'
/// How many numbers are in a text.
pub fn numbers(text: &str) -> usize {
    regex::Regex::new("[0-9]+").unwrap().find_iter(text).count()
}

#[test]
fn finds_all() {
    assert_eq!(numbers("1 and 22"), 2);
}
END
  cat > src/main.rs <<'END'
fn main() {
    let version = serde_json::json!({ "version": "1.2.3" });
    println!("{} numbers", trial::numbers(&version.to_string()));
    if std::env::var_os("WAIT").is_some() {
        let hold = std::env::var_os("HOLD").unwrap();
        std::process::Command::new(hold).status().unwrap();
    }
}
END
  cat > tests/numbers.rs <<'END'
#[test]
fn finds_none() {
    let file = concat!(env!("CARGO_TARGET_TMPDIR"), "/scratch");
    std::fs::write(file, "none").unwrap();
    assert_eq!(trial::numbers(&std::fs::read_to_string(file).unwrap()), 0);
}
END
  cargo build
  cargo test --quiet
  works
}

works() {
  [ "$("$APP/target/debug/trial")" = "3 numbers" ] || fail "the program does not work"
}

# Cargo waits for the compiler, which it asks for its version first. Later its arguments would name
# the build folder, and that would hold it by itself. A RUSTC_WRAPPER would be told to run `rustc`,
# and desilt takes a script with that argument for `rustc` itself.
cargo_waits() {
  RUSTC=$HOLD cargo build
}

program_waits() {
  WAIT=1 cargo run
}

# kind <argument of Cargo>...: a build of its kind, from nothing.
kind() {
  say "cargo $*"
  rm -rf target
  cargo "$@"
  shows offered "$PWD/target"
}

# Somebody's own folders beside what Cargo made keep `target` from going whole. Only the folders of
# the two profiles may go then, and all else has to stay as it is.
goes_in_part() {
  cd "$APP"
  say "two folders in it are somebody's own"
  cargo build --release
  mkdir target/samples target/bench
  echo measured > target/samples/x
  # Called like a profile, but nothing in it shows that Cargo made it.
  echo measured > target/bench/x
  is_held_by_git
  # It stays, so it holds nothing.
  git init --quiet "$APP/target/samples/repository"
  held_in_while "$APP" project_in_use cargo cargo_waits
  only_the_profiles_go
  rm -rf "$APP/target/samples" "$APP/target/bench"
  is_offered_in "$APP"
}

only_the_profiles_go() {
  # What is said about CACHE is said about these two, as everything that is called here sees it.
  local CACHE=("$APP/target/debug" "$APP/target/release")
  through_the_trash profiles_are_offered
  for_good enough profiles_are_offered
  say "made again with: $AGAIN"
  cd "$APP"
  bash -c "$AGAIN"
  works
}

profiles_are_offered() {
  local parts
  shows offered "$APP/target"
  parts=$(jq -r '.parts[]' <<< "$FOUND")
  [ "$parts" = "$(printf '%s\n' "${CACHE[@]}")" ] || fail "these would go: $parts"
  PROMISED=$(jq '.at_least' <<< "$FOUND")
  AGAIN=$(jq -r '.make_again' <<< "$FOUND")
}

every_kind_of_build() {
  cd "$COPY"
  kind build
  kind build --release
  kind build --target aarch64-apple-darwin
  kind build --profile quick
  kind build --timings
  kind doc
  kind test
  kind package
  # What people have after a while.
  say "one after another"
  cargo build --target aarch64-apple-darwin
  cargo build --profile quick --timings
  cargo test
  cargo doc
  shows offered "$COPY/target"
}

# Its members have no build folder of their own.
workspace() {
  say "a workspace, built from one of its members"
  mkdir "$CODE/workspace"
  cd "$CODE/workspace"
  cargo new --quiet --vcs none --lib one
  cargo new --quiet --vcs none two
  printf '[workspace]\nresolver = "3"\nmembers = ["one", "two"]\n' > Cargo.toml
  cd two
  cargo build
  shows offered "$CODE/workspace/target"
  [ ! -e target ] || fail "a member of the workspace has a build folder of its own"
}

# Once an editor has a project open, rust-analyzer checks it with Cargo by itself.
in_an_editor() {
  local looks=0
  say "two projects are open in an editor"
  rm -rf "$COPY/target" "$CODE/workspace/target"
  start_in "$COPY" rust-analyzer editor_waits
  until is_checked "$COPY" && is_checked "$CODE/workspace"; do
    [ "$looks" -lt 120 ] || fail "rust-analyzer did not check the projects"
    sleep 1
    looks=$((looks + 1))
  done
  release
  shows offered "$COPY/target"
  shows offered "$CODE/workspace/target"
}

editor_waits() {
  local folders
  folders='{"name":"copy","uri":"file://'$COPY'"},{"name":"workspace","uri":"file://'$CODE'/workspace"}'
  {
    message '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,
      "capabilities":{"workspace":{"workspaceFolders":true}},"workspaceFolders":['"$folders"']}}'
    message '{"jsonrpc":"2.0","method":"initialized","params":{}}'
    "$HOLD"
  } | rust-analyzer
}

# As the language server protocol has it.
message() {
  printf 'Content-Length: %s\r\n\r\n%s' "${#1}" "$1"
}

is_checked() {
  grep -qs '"reason":"build-finished"' "$1"/target/flycheck*/stdout
}

begin_rule "Cargo $(version_in "$(cargo --version)")"
rustup component add rust-analyzer
make_project
keep_in_git /target
copy_to "$BESIDE"

through_the_trash
say "Cargo has nothing to build"
cargo build 2>&1 | tee "$WORK/build.log"
if grep Compiling "$WORK/build.log"; then fail "Cargo builds what was put back again"; fi
for_good
made_again

is_held_by_git
goes_in_part
held_in_while "$APP" project_in_use cargo cargo_waits
held_in_while "$APP" project_in_use rustc until_released rustc -
held_in_while "$APP" project_in_use rust-analyzer until_released rust-analyzer
held_in_while "$APP" in_use trial program_waits
# No rule names `tail`. What it was given leads into the folder from where it works.
held_in_while "$APP" in_use tail until_released tail -f target/debug/trial.d
offered_while_beside cargo cargo_waits

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use cargo cargo_waits

runs_nothing_of_the_repository
every_kind_of_build
workspace
in_an_editor

passed "$RULE"
