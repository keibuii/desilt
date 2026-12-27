#!/usr/bin/env bash
# Tries the rule `maven-target`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1
source "$ROOT/scripts/verify/projects-lib.sh"

RULE=maven-target
CACHE=("$APP/target")
export MAVEN_ARGS="--batch-mode --no-transfer-progress"

# make_module <folder> <name>: a program with a test and an integration test. It has a file of
# 30 MB, as a build folder without one is too small to tell what its removal frees.
make_module() {
  mkdir -p "$1/src/main/java" "$1/src/main/resources" "$1/src/test/java"
  head -c 30000000 /dev/urandom > "$1/src/main/resources/data.bin"
  pom "$2" > "$1/pom.xml"
  cat > "$1/src/main/java/Trial.java" <<'END'
public class Trial {
    static String text() {
        return Trial.class.getResource("/data.bin") == null ? "no data" : "it works";
    }

    public static void main(String[] args) {
        System.out.println(text());
    }
}
END
  cat > "$1/src/test/java/TrialTest.java" <<'END'
import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class TrialTest {
    @Test
    void works() throws Exception {
        assertEquals("it works", Trial.text());
        if (System.getenv("WAIT") != null) {
            new ProcessBuilder(System.getenv("HOLD")).start().waitFor();
        }
    }
}
END
  sed 's/TrialTest/TrialIT/' "$1/src/test/java/TrialTest.java" > "$1/src/test/java/TrialIT.java"
}

# pom <name>
pom() {
  cat <<END
<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>$1</artifactId>
  <version>1.0</version>
  <properties>
    <maven.compiler.release>17</maven.compiler.release>
    <project.build.sourceEncoding>UTF-8</project.build.sourceEncoding>
  </properties>
  <dependencies>
    <dependency>
      <groupId>org.junit.jupiter</groupId>
      <artifactId>junit-jupiter</artifactId>
      <version>6.1.3</version>
      <scope>test</scope>
    </dependency>
  </dependencies>
  <build>
    <plugins>
      <plugin>
        <artifactId>maven-failsafe-plugin</artifactId>
        <version>3.6.1</version>
        <executions>
          <execution>
            <goals>
              <goal>integration-test</goal>
              <goal>verify</goal>
            </goals>
          </execution>
        </executions>
      </plugin>
    </plugins>
  </build>
</project>
END
}

works() {
  [ "$(java -cp "$APP/target/classes" Trial)" = "it works" ] || fail "the program does not work"
}

# Maven runs the tests in a program of its own, whose arguments name the build folder.
tests_wait() {
  WAIT=1 mvn test
}

# Here they run in Maven itself, so that nothing but its current folder leads to the project.
tests_in_maven_wait() {
  WAIT=1 "${1:-mvn}" test -DforkCount=0
}

# `mvn` is a script, which reads this file first and turns into `java` a moment later.
script_waits() {
  WAIT_IN_SCRIPT=1 mvn compile
}

# kind <what a scan has to say> <argument of Maven>...: a build of its kind, from nothing.
kind() {
  local expected=$1
  shift
  say "mvn $*"
  rm -rf target
  mvn --quiet "$@"
  shows "$expected" "$PWD/target"
}

every_kind_of_build() {
  cd "$COPY"
  kind offered compile
  kind offered test
  kind offered test-compile failsafe:integration-test failsafe:verify
  # These two make a `.jar`, which could be anybody's.
  kind foreign_entry package
  kind foreign_entry verify
}

two_modules() {
  local modules=$CODE/modules
  say "two modules"
  make_module "$modules/one" one
  make_module "$modules/two" two
  cd "$modules"
  cat > pom.xml <<'END'
<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>modules</artifactId>
  <version>1.0</version>
  <packaging>pom</packaging>
  <modules>
    <module>one</module>
    <module>two</module>
  </modules>
</project>
END
  mvn --quiet test
  [ ! -e target ] || fail "the folder around the modules has a build folder of its own"
  shows offered "$modules/one/target"
  shows offered "$modules/two/target"

  say "Maven works in the folder around the modules, which is the repository"
  echo target/ > .gitignore
  git init --quiet
  start_in "$modules" java tests_in_maven_wait
  shows project_in_use "$modules/one/target"
  shows project_in_use "$modules/two/target"
  release
  shows offered "$modules/one/target"

  # Without a repository nothing says that the folder around a module belongs to its project.
  say "the same without a repository"
  rm -rf "$modules/.git"
  start_in "$modules" java tests_in_maven_wait
  shows offered "$modules/one/target"
  shows offered "$modules/two/target"
  release
}

# The client of the Maven daemon alone. It waits half a minute for the Java that it starts, and that
# one leaves the project at once, as it would hold the folder by itself.
client_waits() {
  JAVA_HOME=$WORK/java mvnd compile
}

# The client turns to a program that builds for all projects. That one stays when the build is
# over, with its current folder in the project, and so holds it until somebody stops it.
with_mvnd() {
  brew_install mvndaemon/mvnd/mvnd
  mkdir -p "$WORK/java/bin"
  printf '#!/bin/sh\ncd /\nexec "%s"\n' "$HOLD" > "$WORK/java/bin/java"
  chmod +x "$WORK/java/bin/java"
  held_in_while "$APP" project_in_use mvnd client_waits

  say "$RULE while the daemon of \`mvnd\` works in app, and then waits there"
  start_in "$APP" java tests_in_maven_wait mvnd
  is_held_in "$APP" project_in_use
  release
  programs_in "$APP"
  is_held_in "$APP" project_in_use
  mvnd --stop
  while programs_in "$APP" | grep '^java '; do sleep 1; done
  is_offered_in "$APP"
}

brew_install maven
begin_rule "Maven $(version_in "$(mvn --version)")"
# shellcheck disable=SC2016 # Maven reads it.
echo '[ -z "${WAIT_IN_SCRIPT:-}" ] || "$HOLD"' > "$HOME/.mavenrc"

say "make a project with a dependency, and test it"
make_module "$APP" trial
cd "$APP"
mvn test
works
keep_in_git target/
copy_to "$BESIDE"

through_the_trash
for_good
made_again

is_held_for_its_content
held_in_while "$APP" project_in_use java tests_in_maven_wait
held_in_while "$APP" project_in_use mvn script_waits
held_in_while "$APP" in_use java tests_wait
offered_while_beside java tests_in_maven_wait

say "outside of Git"
copy_to "$COPY"
is_offered_in "$COPY"
held_in_while "$COPY" project_in_use java tests_in_maven_wait

runs_nothing_of_the_repository
every_kind_of_build
two_modules
with_mvnd

passed "$RULE"
