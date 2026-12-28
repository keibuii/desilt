# desilt

Finds caches on your Mac, and build folders in your projects, tells you how much space you would really get back, and removes only what you choose.

[Tiếng Việt](README.vi.md)

> **Not released yet.** There is no package to install, only the source code. Each rule was tried for real on a throwaway Mac of GitHub (macOS 26.7.3, Apple silicon), and `desilt explain <id>` shows the version that was tried. For [build folders in projects](#build-folders-in-your-projects) that was done for each way to make them again, and a folder is held when its way was not tried. Works on macOS only; Windows is planned.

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
| `desilt scan <folder>` | Shows the [build folders](#build-folders-in-your-projects) below a folder, and no caches. Only reads. `.` is the folder you are in. Name several to search them all. `--json` works here too. |
| `desilt clean <folder>` | Lets you choose among them, with nothing selected, shows the plan, asks, then cleans. |
| `desilt clean <folder> --dry-run` | Shows the plan for every folder that can be selected, and which ones are left alone and why. Changes nothing. |
| `desilt clean <folder> --only <id>,<id>` | Offers only folders of these rules. You still choose. |
| `desilt clean <folder> --only <id> --yes` | Takes every folder of these rules that can be selected, without asking. `--yes` without `--only` removes nothing. |

**With a folder or without:** `desilt clean` is about the caches of your whole home, wherever you are. `desilt clean .` is about the build folders below the folder you are in, and about no cache.

In the list, the arrow keys move, Space turns a line on or off, `a` turns all on or off, Enter shows the plan, and Esc cancels. Nothing is removed before you answer `y`.

**The Trash:** files go to the Trash, so the space comes back only when you empty it. Of a cache, only what is in the folder goes there, so the folder stays and fills up again as its program runs. What uv, npm, pip, pnpm and Go clean with their own command is gone for good. The plan lists the two apart.

**Exit codes:** `0` done or cancelled, `1` failed, `2` wrong usage, `3` something was skipped or could not be cleaned. When you name a folder to search, a build folder that is only listed as held does not count.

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

## Build folders in your projects

A developer often has more in the build folders of the projects than in caches: `target`, `node_modules`, `.venv` and `.next`. `desilt` looks for them only below a folder that you name, and then it looks at no cache.

`scan <folder>` only looks. `clean <folder>` lets you choose, shows the plan and asks, and then moves what you chose to the Trash. **It really removes folders from your projects**, and it was [tried on small ones only](#limits), so read the plan before you answer `y`.

This is what a scan prints for the made-up projects of the [demo](#try-it-without-risk):

```
$ desilt scan ~/code

Looking for build folders in ~/code, which can take a while...

IN YOUR PROJECTS                 at least   last changed
  [ ] engine/target              6 MB       3 days ago
  [ ] parser/target              5 MB       12 days ago; only `debug`, as `samples` is not known as something Cargo makes
  [ ] shop/node_modules          4 MB       8 months ago
  [ ] old-tool/node_modules      3 MB       skipped: Git does not ignore everything in it
  [ ] shop/.next                 2 MB       8 months ago
  [ ] api/.venv                  1 MB       skipped: nothing here says which packages to install again

Nothing is selected for you.     Next: desilt clean ~/code
```

`last changed` is when something in the folder was last written, which is the last build or install. It is not the last time you used it.

**Nothing is ever selected for you.** `clean <folder>` shows the list with every line off.

A folder is listed when it has the name that a tool uses, with that tool's file beside it (`Cargo.toml`, `package.json`, `pom.xml` and so on). A Python environment needs no file beside it, but has to have `pyvenv.cfg` in it. It can be selected only when all four of these are true:

1. **By its names, the tool made it, and nothing foreign is in it.** The folder has a sign of the tool inside (`node_modules` needs none, as the name is Node's own). In a `target` or a Python environment, everything at the first level has to have a name that the tool is known to use. Only names are looked at, so your own files under such a name, such as `target/doc`, `.venv/lib` or `.venv/share/man`, pass as the tool's. `node_modules` and `.next` are not checked entry by entry. When something foreign is in the `target` of Cargo, only the folders in it that have a `.cargo-lock`, such as `debug` and `release`, can go, and everything else in it stays.
2. **There is something to make it again from.** Installed packages need a list right beside the folder: a lockfile, or `requirements.txt` for Python. `desilt` only sees that the file is there. It does not read it, so an empty or outdated one passes. For `node_modules`, what is inside also has to show that the tool of that lockfile installed it, except with Bun, which leaves such a sign only with isolated installs, the default for new workspaces: beside its lockfile there may be none of another tool. When the files beside the folder, or in a folder above it in the same Git repository, are of more than one tool and any of these could have installed it, it is held, as the command of the wrong one may fail. What a build made needs only the project's own file.
3. **Git sees nothing in it.** Nothing in it is committed or staged, and nothing in it is new without being ignored. When Git cannot answer, the folder is held. A project that does not use Git passes, and its line says `not in Git`.
4. **It is not in use.** No program runs from the folder or was started with its path, and no tool of its kind, such as `cargo` or `node`, is working in the project or was given a path in it. A terminal that is open there does not count.

A folder is also held when it holds a repository or a checkout (of Git, Subversion, Mercurial or Jujutsu), cannot be read completely or belongs to another user. A held folder is still listed, with the reason. Links are not followed and other disks are left alone, so nothing behind either is listed.

No code of your projects is run. The only program that is asked about them is Git, which may not write or use the network.

**Right before a folder is removed, everything is asked again** about that one folder. When something changed, it is skipped. The whole folder goes to the Trash as one item, so that you can put it back. Where only parts of a `target` go, each part is an item of its own. As many of them have the same name there, the log `~/Library/Logs/desilt/operations.jsonl` says of each where it lies (`moved_to`). With `--permanent` it is deleted.

| Item | Id | Folder | What it costs you |
|---|---|---|---|
| Cargo build folder | `cargo-target` | `target` | The next build takes much longer. Programs you built are in it too |
| Maven build folder | `maven-target` | `target` | The next build takes longer. The reports of earlier test runs do not come back |
| Next.js build folder | `next-build` | `.next` | The application has to be built again, with its packages installed first. Pages and data that it stored while it ran do not come back as they were |
| Installed packages | `node-modules` | `node_modules` | Packages have to be installed again. Changes made by hand in a package, packages that were linked or not saved, and anything of your own in the folder are gone. Code that a tool generated into a package does not come back by itself. A package that is gone from its server, or needs a login, may not install again. `npm ci` needs the flags that the lockfile was made with, such as `--legacy-peer-deps` |
| Python environment | `python-venv` | `.venv`, `venv` | Packages have to be installed again. Packages added by hand that no file lists are gone. A package that is gone from its server, or needs a login, may not install again. A `requirements.txt` may name no versions, so other ones may be installed. What only another file lists, such as `requirements-dev.txt`, or what `pip install -e .[dev]` added, does not come back. `uv sync` and `poetry install` leave out the extras and the optional groups of a project, and `uv sync` also leaves out the other members of a workspace. The new environment may use another version of Python, for which a package may not install in the version that is written down |
| sbt build folder | `sbt-target` | `target` | The next build takes longer. The reports of earlier test runs and the history of typed commands do not come back |

What it cannot do with build folders:

- Documents, Desktop, Downloads and the other protected folders are refused, so a project in one of them cannot be cleaned. The folder you name has to be inside your home folder, and cannot be your home folder itself.
- In a monorepo only a `node_modules` with a lockfile beside it can be selected, usually the one at the top. Those of the packages inside are held, and counted in one line.
- Outside of a Git repository nothing says where a project ends, so `desilt` does not look for lockfiles in the folders above. A package that npm installed before it became a part of a pnpm workspace is then still shown with `npm ci`. The look into the folders above ends at the root of a repository, so a submodule or a repository inside another one is not covered either.
- A uv or PDM project that also keeps a `requirements.txt` is held, as pip could have filled its `.venv` too, and `desilt` cannot tell which of them did.
- What Deno, PDM, Poetry or Pipenv installed is recognised when the lockfile of that tool is beside it, and so is what Bun installed with its older `bun.lockb`. Removing these has not been tried, so they are held.
- A Python environment is held when a package put a folder such as `etc` or `share` right in it, as people keep files there too. This was seen with JupyterLab. A `share` that holds only `man`, the folder for manual pages, does not count, and that is all that matplotlib, PyTorch and IPython put there. Pipenv puts a `src` there, so what it made is held for that as well.
- A foreign file deeper than the first level is not seen, and neither is anything that you added inside `node_modules` or `.next`. This is a reason to leave the Trash on.
- When something foreign is in the `target` of Cargo, `doc`, `tmp` and the folders for other platforms stay too, as nothing in them shows for sure that Cargo made them. A program that reads the JSON has to look at `parts`, which then lists what would go instead of `path`.
- A build folder that you put somewhere else, or named otherwise (`CARGO_TARGET_DIR`, `distDir`), is not found.
- A packaged Maven project is held, as `desilt` cannot tell its `.jar` from one that you put there. So is the `target` of an sbt 2 project, but the `target` in its folder `project` can be selected.
- Git is the only version control that is asked. A project under Subversion, Mercurial or a Jujutsu without `.git`, or a work tree kept apart from its repository, as some do for dotfiles, counts as `not in Git`, so what is committed in the folder is not seen.
- Outside of Git, `desilt` does not see that Maven is working in the folder around a module. In a submodule it does not see a tool that works in the outer project.
- A program that uses the folder may not be seen when it was given a relative path and has changed its own folder since, when that path is glued to an option (`-dtarget/doc`) or any path goes through a link, when it has written over its arguments, when it only has a file in the folder open, or when it runs in a container or a virtual machine.
- It cannot tell whether your source still builds.

## What protects your files

- Only known cache folders can be cleaned, and when you name folders, only build folders below them. Documents, Desktop, Downloads, Pictures, iCloud Drive, Mail, Messages, keychains, `.ssh` and `Library/Application Support`, where browsers keep bookmarks and passwords, are refused whatever a rule says.
- A folder is left alone when it is reached through a link, is on another disk, or belongs to another user. So is one that would go to the Trash but holds a repository or a checkout that the rule does not expect.
- A cache is skipped while its application runs. Microsoft Edge can go on running in the background for about a minute after it was quit, and its cache is skipped for that long.
- Right before removal everything is checked again. A folder that was replaced since the scan is skipped.
- `scan` and `--dry-run` are never given the code that removes files. The compiler checks that.
- It removes nothing when run as root, has no network code, and collects nothing.
- What is about to be removed is first written to `~/Library/Logs/desilt/operations.jsonl`. When that fails, nothing is removed.

**No cleaner is perfectly safe. Keep a backup.**

## Limits

- Removal was tried only on macOS 26.7.3 with Apple silicon, and mostly with one version of each program. Reading was tried on macOS 27.3 too.
- Of the caches, only the Cargo registry cache was moved to the Trash. The other rules for caches that use the Trash were tried with `--permanent`; they all move files with the same code.
- Build folders were tried on small projects made for that, once for each way to make them again: with Cargo, Maven, sbt 1, Next.js, npm, pnpm, Yarn 1 and 4, Bun, uv and pip. Each folder was moved to the Trash and put back, then deleted for good, then made again with the command that `desilt` shows, and the project worked again. A `target` with folders of somebody else in it was tried too: only `debug` and `release` went, and every other file stayed as it was.
- The browsers were tried without an account signed in to the browser itself, and without extensions that a user installed. What was checked is that the cleaning changed no file of the profile, and that the login cookie of a test website, the data it had stored and a bookmark were still there afterwards.
- A cache that you moved to another place is shown, not cleaned.
- It does not look for Docker images or duplicate files, and does not uninstall applications.

## Try it without risk

In a copy of this repository, `scripts/demo.sh` runs the real program on a made-up home folder, so that you can try `clean` too:

```bash
scripts/demo.sh          # what can be cleaned
scripts/demo.sh clean    # choose, see the plan, clean
scripts/demo.sh check    # what is gone, and whether your files were kept
scripts/demo.sh reset    # put the made-up files back

scripts/demo.sh scan target/demo/home/code     # build folders of made-up projects
scripts/demo.sh clean target/demo/home/code    # choose among them, clean
```

It takes about 210 MB in `target/demo`. Do not put real files there. [More about the demo](docs/demo.md) (in Vietnamese).

## Develop

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check licenses sources advisories
```

A rule is a folder in `rules/macos`, or in `rules/projects` for build folders: `rule.toml` says what it cleans and gives the official source, and `fixture.toml` lists what must go and what must stay.

The documents are in Vietnamese: [design](docs/2026-12-26-desilt-design.md), [architecture](docs/architecture.md), [call flow](docs/call-flow.md), [code conventions](docs/code-conventions.md), [Git workflow](docs/git-workflow.md).

## License

There is no license yet, as the tool is still being tried. Until there is one, you may read the code here, but not use it in your own work or pass it on.
