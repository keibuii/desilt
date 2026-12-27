# desilt

Finds caches on your Mac, tells you how much space you would really get back, and removes only what you choose.

[Tiếng Việt](README.vi.md)

> **Not released yet.** There is no package to install, only the source code. Each rule was tried for real on a throwaway Mac of GitHub (macOS 26.7.3, Apple silicon), and `desilt explain <id>` shows the version that was tried. Works on macOS only; Windows is planned.

```
$ desilt scan

SAFE: comes back by itself       at least
  [x] Brave cache                4 MB
  [x] Cargo registry cache       3 MB
  [ ] Firefox cache              5 MB      skipped while Firefox or Firefox Developer Edition or Firefox Nightly is running
  [x] Go build cache             3 MB
  [x] Google Chrome cache        8 MB
  [x] Homebrew downloads         7 MB
  [x] Microsoft Edge cache       3 MB
  [x] npm download cache         3 MB
  [x] pip download cache         2 MB

REBUILD: you may have to download or build again
  [ ] Cargo Git sources          4 MB
  [ ] Go module cache            2 MB
  [ ] Gradle caches              11 MB
  [ ] Playwright browsers        5 MB      run `npx playwright install` afterwards
  [ ] pnpm package store         unknown   what it frees is known only after cleaning
  [ ] uv download cache          8 MB
  [ ] uv unused cache entries    unknown   what it frees is known only after cleaning
  [ ] Xcode derived data         9 MB

NOT RECOGNIZED: shown only, never deleted
      ~/Library/Caches/Some Other App 101 MB

Selected: at least 33 MB        Next: desilt clean
```

This is the output for a made-up home folder. You can [try the same](#try-it-without-risk).

## What it does differently

- **It does not promise too much.** Files on a Mac can share their data, so adding up their sizes gives more than you get back. "At least" counts only the data that belongs to the chosen files alone.
- **It says why something can go.** `desilt explain <id>` shows what made the files, how they come back, what that costs you, and the official source.
- **It does not guess.** A big folder that no rule knows is shown, and cannot be selected.

## Install

It is not on Homebrew or crates.io yet. With [Rust](https://rustup.rs) 1.100 or later, in a copy of this repository:

```bash
cargo install --locked --path crates/cli
```

## Use

| Command | What it does |
|---|---|
| `desilt` or `desilt scan` | Shows what can be cleaned. Only reads. |
| `desilt scan --personal` | Also shows the size of Downloads and Trash. macOS may ask you to allow that. |
| `desilt scan --json` | Prints JSON, with sizes in bytes. |
| `desilt explain <id>` | Shows everything about one rule. |
| `desilt clean` | Lets you choose, shows the plan, asks, then cleans. |
| `desilt clean --dry-run` | Shows the plan and changes nothing. |
| `desilt clean --only <id>,<id>` | Takes only these rules. |
| `desilt clean --yes` | Does not ask. Without `--only`, takes what `scan` marks with `[x]`. |
| `desilt clean --permanent` | Deletes instead of moving to the Trash. This cannot be undone. |

In the list, the arrow keys move, Space turns a line on or off, `a` turns all on or off, Enter shows the plan, and Esc cancels. Nothing is removed before you answer `y`.

**The Trash:** files go to the Trash, so the space comes back only when you empty it. What uv, npm, pip, pnpm and Go clean with their own command is gone for good. The plan lists the two apart.

**Exit codes:** `0` done or cancelled, `1` failed, `2` wrong usage, `3` something was skipped or could not be cleaned.

## What it can clean

**SAFE** comes back by itself and is selected for you. **REBUILD** may cost you a long download or build, and is never selected for you.

| Item | Id | Group | How | What it costs you |
|---|---|---|---|---|
| Brave cache | `brave-cache` | SAFE | Trash | Pages load slower the first time |
| Google Chrome cache | `chrome-cache` | SAFE | Trash | Pages load slower the first time |
| Microsoft Edge cache | `edge-cache` | SAFE | Trash | Pages load slower the first time |
| Firefox cache | `firefox-cache` | SAFE | Trash | Pages load slower the first time |
| Cargo registry cache | `cargo-registry` | SAFE | Trash | The next build downloads again |
| Homebrew downloads | `homebrew-cache` | SAFE | Trash | Installing the same version again downloads it again |
| Go build cache | `go-build-cache` | SAFE | `go clean -cache` | The next build and test run take longer |
| npm download cache | `npm-cache` | SAFE | `npm cache clean --force` | The next install downloads again |
| pip download cache | `pip-cache` | SAFE | `pip3 cache purge` | The next install downloads again |
| Cargo Git sources | `cargo-git` | REBUILD | Trash | A repository that is gone from its server cannot be fetched again |
| Go module cache | `go-module-cache` | REBUILD | `go clean -modcache` | A module that is gone from its server and its proxy cannot be fetched again |
| Gradle caches | `gradle-cache` | REBUILD | Trash | The next build of every project takes much longer. A dependency that is gone from its server cannot be fetched again |
| Playwright browsers | `playwright-browsers` | REBUILD | Trash | Playwright stops working until you run `npx playwright install` |
| pnpm package store | `pnpm-store` | REBUILD | `pnpm store prune` | You have to run `pnpm install` again in a project with links into this store (pnpm's global virtual store) if it was moved since its last `pnpm install`, or if its disk is not connected while this is cleaned. Removes what nothing uses, pnpm's list of known packages, and pnpm versions that were not used since the last time this was cleaned. Needs pnpm 12.23 or later |
| uv download cache | `uv-cache` | REBUILD | `uv cache clean` | The next install downloads again. Packages added by hand to an environment in the cache are gone |
| uv unused cache entries | `uv-cache-unused` | REBUILD | `uv cache prune` | The next run of a `uvx` tool or script takes longer. Packages added by hand to an environment in the cache are gone |
| Xcode derived data | `xcode-derived-data` | REBUILD | Trash | The next build takes much longer. Logs and test results of past runs do not come back |

With `--projects <FOLDER>`, `desilt` looks for these build folders in your projects instead of caches, but none of them can be cleaned yet, because removing them has not been tried.

| Item | Id | Folder | Can be cleaned | What it costs you |
|---|---|---|---|---|
| Cargo build folder | `cargo-target` | `target` | Not yet | The next build takes much longer. Programs you built are in it too |
| Maven build folder | `maven-target` | `target` | Not yet | The next build takes longer. The reports of earlier test runs do not come back |
| Next.js build folder | `next-build` | `.next` | Not yet | The application has to be built again. Pages and data that it stored while it ran do not come back as they were |
| Installed packages | `node-modules` | `node_modules` | Not yet | Packages have to be installed again. Changes made by hand in a package, and packages that were linked or not saved, are gone. Code that a tool generated into a package does not come back by itself |
| Python environment | `python-venv` | `.venv`, `venv` | Not yet | Packages have to be installed again. Packages added by hand that no file lists are gone |
| sbt build folder | `sbt-target` | `target` | Not yet | The next build takes longer. The reports of earlier test runs and the history of typed commands do not come back |

## What protects your files

- Only known cache folders can be cleaned. Documents, Desktop, Downloads, Pictures, iCloud Drive, Mail, Messages, keychains, `.ssh` and `Library/Application Support`, where browsers keep bookmarks and passwords, are refused whatever a rule says.
- A folder is left alone when it is reached through a link, is on another disk, or belongs to another user. So is one that would go to the Trash but holds a Git repository that the rule does not expect.
- A cache is skipped while its application runs. Microsoft Edge can go on running in the background for about a minute after it was quit, and its cache is skipped for that long.
- Right before removal everything is checked again. A folder that was replaced since the scan is skipped.
- `scan` and `--dry-run` are never given the code that removes files. The compiler checks that.
- It removes nothing when run as root, has no network code, and collects nothing.
- What is about to be removed is first written to `~/Library/Logs/desilt/operations.jsonl`. When that fails, nothing is removed.

**No cleaner is perfectly safe. Keep a backup.**

## Limits

- Removal was tried only on macOS 26.7.3 with Apple silicon, and mostly with one version of each program. Reading was tried on macOS 27.3 too.
- Moving to the Trash was tried only with the Cargo registry cache. The other rules that use the Trash were tried with `--permanent`; they all move files with the same code.
- The browsers were tried without an account signed in to the browser itself, and without extensions that a user installed. What was checked is that the cleaning changed no file of the profile, and that the login cookie of a test website, the data it had stored and a bookmark were still there afterwards.
- A cache that you moved to another place is shown, not cleaned.
- It does not look for `node_modules`, build folders in your projects, Docker images or duplicate files, and does not uninstall applications.

## Try it without risk

In a copy of this repository, `scripts/demo.sh` runs the real program on a made-up home folder, so that you can try `clean` too:

```bash
scripts/demo.sh          # what can be cleaned
scripts/demo.sh clean    # choose, see the plan, clean
scripts/demo.sh check    # what is gone, and whether your files were kept
scripts/demo.sh reset    # put the made-up files back
```

It takes about 180 MB in `target/demo`. Do not put real files there. [More about the demo](docs/demo.md) (in Vietnamese).

## Develop

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check licenses sources advisories
```

A rule is a folder in `rules/macos`: `rule.toml` says what it cleans and gives the official source, and `fixture.toml` lists what must go and what must stay.

The documents are in Vietnamese: [design](docs/2026-12-26-desilt-design.md), [architecture](docs/architecture.md), [call flow](docs/call-flow.md), [code conventions](docs/code-conventions.md), [Git workflow](docs/git-workflow.md).

## License

There is no license yet, as the tool is still being tried. Until there is one, you may read the code here, but not use it in your own work or pass it on.
