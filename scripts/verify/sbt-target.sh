#!/usr/bin/env bash
# Tries the rule `sbt-target`, with sbt 1, and what the rule does with a project of sbt 2.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects-lib.sh"

RULE=sbt-target
# sbt compiles the build itself in the second one.
CACHE=("$APP/target" "$APP/project/target")
SBT_1=1.13.2
SBT_2=2.1.4
SCALA=3.9.0

# make_project <folder> <version of sbt>: a program with a test. It has a file of 30 MB, as a build
# folder without one is too small to tell what its removal frees.
make_project() {
  mkdir -p "$1/project" "$1/src/main/scala" "$1/src/main/resources" "$1/src/test/scala"
  echo "sbt.version=$2" > "$1/project/build.properties"
  head -c 30000000 /dev/urandom > "$1/src/main/resources/data.bin"
  cat > "$1/build.sbt" <<END
name := "trial"
scalaVersion := "$SCALA"
crossScalaVersions := Seq("$SCALA", "2.13.18")
libraryDependencies += "org.scalameta" %% "munit" % "1.3.7" % Test

lazy val waits = taskKey[Unit]("Runs until it is released")
waits := { scala.sys.process.Process(sys.env("HOLD")).!; () }
END
  cat > "$1/src/main/scala/Trial.scala" <<'END'
object Trial {
  def text: String =
    if (getClass.getResource("/data.bin") == null) "it works" else "it works, with its data"

  def main(args: Array[String]): Unit = println(text)
}
END
  cat > "$1/src/test/scala/TrialTest.scala" <<'END'
class TrialTest extends munit.FunSuite {
  test("works") { assertEquals(Trial.text, "it works, with its data") }
}
END
}

works() {
  [[ "$(java -cp "$(cat "$WORK/classpath")" Trial)" == "it works"* ]] ||
    fail "the program does not work"
}

# What the rule says compiles all again. The files that belong to the program are copied by every
# command that needs them.
runs_with_its_data() {
  say "sbt run"
  cd "$APP"
  sbt run | tee "$WORK/build.log"
  grep "it works, with its data" "$WORK/build.log"
  if grep compiling "$WORK/build.log"; then fail "sbt had something left to compile"; fi
}

# The shell of sbt, with somebody typing.
shell_waits() {
  printf 'waits\nexit\n' | sbt
}

# `sbt` is a script, which asks Java for its version and turns into it a moment later.
script_waits() {
  JAVACMD=$HOLD sbt compile
}

# The client starts a server with the script that it is given, and waits for it.
client_waits() {
  "$(compgen -G "$HOME/.cache/sbt/boot/sbtn/*/sbtn")" --sbt-script="$HOLD" compile
}

# A server goes on when the command that started it is over, and waits for the next one.
client_and_server() {
  say "$RULE while the server of \`sbtn\` works in app, and then waits there"
  start_in "$APP" java sbt --client waits
  is_held_in "$APP" project_in_use
  release
  programs_in "$APP"
  is_held_in "$APP" project_in_use
  cd "$APP"
  shut_down
  is_offered_in "$APP"
}

shut_down() {
  sbt --client shutdown
  while programs_in "$PWD" | grep '^java '; do sleep 1; done
}

# kind <argument of sbt>...: a build of its kind, from nothing.
kind() {
  say "sbt $*"
  rm -rf target project/target
  sbt "$@"
  shows offered "$PWD/target"
  shows offered "$PWD/project/target"
  show_versioned
}

# The rule knows a folder with the name of a version by what is in it.
show_versioned() {
  local folder
  for folder in "$PWD"/target/scala-* "$PWD"/project/target/scala-*; do
    tell_first_level "$folder"
  done
  find . -type d -name target -prune
}

every_kind_of_build() {
  cd "$COPY"
  kind compile
  kind test
  kind package
  kind +compile
}

# One of them lies in a folder without a `build.sbt`, where the rule does not look. The other has
# nothing to compile, so its `scala-*` has no `zinc`. It has `update`, a name that anybody may use.
two_projects() {
  say "two projects in one build"
  make_project "$CODE/two" "$SBT_1"
  cd "$CODE/two"
  mkdir core
  mv src core
  echo 'lazy val core = project.settings(scalaVersion := "'"$SCALA"'", libraryDependencies += "org.scalameta" %% "munit" % "1.3.7" % Test)' >> build.sbt
  echo 'lazy val root = project.in(file(".")).aggregate(core)' >> build.sbt
  sbt test
  show_versioned
  shows foreign_entry "$CODE/two/target"
  shows offered "$CODE/two/project/target"
  shows not_found "$CODE/two/core/target"
}

# sbt 2 builds a project into `out`, a name that anybody may use, so that is held. For the build
# itself it has only names that sbt 1 has too, so nothing tells the two apart and the folder is
# offered. That has to be right as well: only it goes, and the same command brings it back.
made_by_sbt_2() {
  say "sbt 2"
  make_project "$CODE/new" "$SBT_2"
  cd "$CODE/new"
  sbt compile
  shut_down
  find . -type d -name target -prune
  shows foreign_entry "$CODE/new/target"
  shows offered "$CODE/new/project/target"
  beside_the_build > "$WORK/new.before"
  "$DESILT" clean --projects "$CODE/new" --only "$RULE" --yes --permanent
  [ ! -e project/target ] || fail "still there: $CODE/new/project/target"
  beside_the_build > "$WORK/new.after"
  same "$WORK/new.before" "$WORK/new.after" "all else in the project, and the Trash"
  bash -c "$(jq -r .make_again <<< "$FOUND")"
  shut_down
  shows offered "$CODE/new/project/target"
}

# All of that project but the folder that goes, and what is in the Trash.
beside_the_build() {
  fingerprint "$CODE/new" -path "$CODE/new/project/target" -prune -o
  in_trash
}

brew_install sbt
begin_rule "sbt $SBT_1"

say "make a project with a dependency, and test it"
make_project "$APP" "$SBT_1"
cd "$APP"
sbt test | tee "$WORK/build.log"
grep "welcome to sbt $SBT_1" "$WORK/build.log"
sbt "export Runtime / fullClasspath" | tee "$WORK/build.log"
grep "^$APP/target/scala-" "$WORK/build.log" > "$WORK/classpath"
works
keep_in_git target/ .bsp/
copy_to "$BESIDE"

through_the_trash
for_good
made_again
runs_with_its_data

is_held_for_its_content
held_in_while "$APP" project_in_use java shell_waits
held_in_while "$APP" project_in_use sbt script_waits
client_and_server
held_in_while "$APP" project_in_use sbtn client_waits
offered_while_beside java shell_waits

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use java shell_waits

runs_nothing_of_the_repository
every_kind_of_build
two_projects
made_by_sbt_2

passed "$RULE"
