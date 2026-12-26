#!/usr/bin/env bash
# Tries the rule `homebrew-cache`.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh" || exit 1

BREW=$HOME/Library/Caches/Homebrew
CACHE=("$BREW/downloads" "$BREW/api" "$BREW/api-source" "$BREW/bootsnap")

# Homebrew moves a file that a formula overwrites to `Backup`, beside what the rule names.
make_a_backup() {
  mkdir -p "$BREW/Backup/bin"
  echo 'made by the user' > "$BREW/Backup/bin/trial"
}

# leads_nowhere <pattern>: there is such a link, and what it leads to is gone.
leads_nowhere() {
  local link links
  links=$(compgen -G "$1") || fail "no link is there: $1"
  while IFS= read -r link; do
    [ -L "$link" ] && [ ! -e "$link" ] || fail "it still leads somewhere: $link"
  done <<< "$links"
}

# Homebrew runs what a Brewfile says, so it runs for as long as that takes.
make_waiting_brewfile() {
  echo "system \"$HOLD\"" > "$WORK/Brewfile"
}

works() {
  "$@" hello
  [ -d /Applications/Rectangle.app ] || fail "the application is gone"
}

# Otherwise it may update itself in the middle of the trial.
brew update --quiet
begin "Homebrew $(version_in "$(brew --version)")" homebrew-cache
say "install a formula and a cask"
brew install hello
brew install --cask rectangle
# For this alone Homebrew needs the source of a formula, which it keeps in `api-source`.
brew fetch --build-from-source hello
make_a_backup
make_waiting_brewfile
ls -l "$BREW"/hello* "$BREW"/Cask/rectangle*
AROUND=("$BREW" "$(brew --cellar)/hello" "$(brew --caskroom)" "$(brew --prefix)/var/homebrew")

is_offered homebrew-cache
held_while homebrew-cache brew brew bundle check --file "$WORK/Brewfile"

clean_all homebrew-cache
is_emptied
say "links that lead nowhere now"
ls -l "$BREW"/hello* "$BREW"/Cask/rectangle*
leads_nowhere "$BREW/hello--*"
leads_nowhere "$BREW/Cask/rectangle--*"

say "Homebrew after it"
works offline
brew reinstall hello
brew uninstall hello
brew install hello
brew install figlet
brew reinstall figlet
brew reinstall --cask rectangle
brew uninstall --cask rectangle
brew install --cask rectangle
works env
[ "$(cat "$BREW/Backup/bin/trial")" = 'made by the user' ] || fail "the backup changed"

passed homebrew-cache
