#!/usr/bin/env bash
# Fails when a source file has more than 400 lines of code. Blank lines and
# `//` comments do not count, and counting stops at the first `#[cfg(test)]`.
set -euo pipefail

cd "$(dirname "$0")/.."

find crates/*/src -type f -name '*.rs' -exec awk -v max=400 '
  function report() {
    if (lines > max) {
      printf "%s: %d lines of code (max %d)\n", file, lines, max
      failed = 1
    }
  }
  FNR == 1 { report(); file = FILENAME; lines = 0; in_tests = 0 }
  /^[[:space:]]*#\[cfg\(test\)\]/ { in_tests = 1 }
  !in_tests && !/^[[:space:]]*($|\/\/)/ { lines++ }
  END { report(); exit failed }
' {} +
