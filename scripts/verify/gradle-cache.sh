#!/usr/bin/env bash
# Tries the rule `gradle-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

CACHE=("$HOME/.gradle/caches" "$HOME/.gradle/wrapper/dists")
AROUND=("$HOME/.gradle" "$APP")

make_project() {
  mkdir -p "$HOME/.gradle/init.d" "$APP/src/main/java"
  echo 'org.gradle.parallel=true' >> "$HOME/.gradle/gradle.properties"
  echo 'println("the init script of the user runs")' > "$HOME/.gradle/init.d/trial.gradle"
  cd "$APP"
  echo 'rootProject.name = "trial"' > settings.gradle
  cat > build.gradle <<'END'
plugins { id 'application' }
repositories { mavenCentral() }
dependencies { implementation 'com.google.guava:guava:33.4.0-jre' }
application { mainClass = 'Trial' }
END
  cat > src/main/java/Trial.java <<'END'
import com.google.common.base.Joiner;

public class Trial {
    public static void main(String[] args) {
        System.out.println(Joiner.on(' ').join("it", "works"));
    }
}
END
  gradle wrapper
}

builds() {
  ./gradlew installDist
  works
}

works() {
  [ "$("$@" ./build/install/trial/bin/trial)" = "it works" ] || fail "the program does not work"
}

# A build leaves a daemon behind, which waits for the next one. It is stopped once it was seen.
daemon_waits() {
  ./gradlew --status
  "$HOLD"
  stop_daemons
}

stop_daemons() {
  ./gradlew --stop
  while pgrep -x java; do sleep 1; done
}

# held_while_editing <name> <cask> <application>: with nothing but that editor running.
held_while_editing() {
  local app="/Applications/$3.app"
  # More than 1 GB, and the server sometimes breaks off. The second try goes on from there.
  brew install --quiet --cask "$2" || brew install --quiet --cask "$2"
  # Without this macOS asks whether to open what was downloaded.
  xattr -dr com.apple.quarantine "$app"
  held_while gradle-cache "$1" until_released "$app/Contents/MacOS/$1"
}

begin "Gradle $(version_in "$(gradle --version)")" gradle-cache
say "make a project with one dependency, and build it with its wrapper"
make_project
builds
held_while gradle-cache java daemon_waits

clean_all gradle-cache
is_emptied

say "the project after it"
works offline
rm -r build .gradle
builds | tee "$WORK/build.log"
grep "the init script of the user runs" "$WORK/build.log"
stop_daemons

say "the two editors that the rule names"
held_while_editing studio android-studio "Android Studio"
held_while_editing idea intellij-idea-oss "IntelliJ IDEA OSS"

passed gradle-cache
