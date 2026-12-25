#!/usr/bin/env bash
# Fails when a source file has more than 400 lines of code. Blank lines and
# `//` comments do not count. Neither does a top-level inline test module: from
# `#[cfg(test)]` followed by `mod name {` to the next `}` in column 0, where
# rustfmt puts the closing brace.
set -euo pipefail

cd "$(dirname "$0")/.."

find crates/*/src -type f -name '*.rs' -exec awk -v max=400 '
  function report() {
    # Held lines that never reached a test module are ordinary code.
    lines += held
    if (lines > max) {
      printf "%s: %d lines of code (max %d)\n", file, lines, max
      failed = 1
    }
  }
  # Drops the leading attributes of `text`. `depth` stays above zero while an
  # attribute continues on the next line.
  function after_attributes(text,    i, c) {
    sub(/^[[:space:]]+/, "", text)
    while (text != "" && (depth > 0 || text ~ /^#\[/)) {
      for (i = 1; i <= length(text); i++) {
        c = substr(text, i, 1)
        if (c == "[") depth++
        if (c == "]" && --depth == 0) break
      }
      text = substr(text, i + 1)
      sub(/^[[:space:]]+/, "", text)
    }
    return text
  }
  FNR == 1 {
    if (NR > 1) report()
    file = FILENAME; lines = 0; held = 0; depth = 0; in_tests = 0
  }
  in_tests { if (/^\}/) in_tests = 0; next }
  /^[[:space:]]*($|\/\/)/ { next }
  # Indented attributes are not matched: a nested test module is counted.
  !held && !/^#\[cfg\(test\)\]/ { lines++; next }
  {
    held++
    code = $0
    gsub(/"([^"\\]|\\.)*"/, "\"\"", code)
    sub(/\/\/.*/, "", code)
    code = after_attributes(code)
    if (code == "") next
    if (code ~ /^(pub(\([^)]*\))?[[:space:]]+)?mod[[:space:]]+[A-Za-z0-9_#]+[[:space:]]*\{/) {
      # A module closed on its own line leaves nothing to skip.
      in_tests = code !~ /\}[[:space:]]*$/
    }
    else lines += held
    held = 0
  }
  END { report(); exit failed }
' {} +
