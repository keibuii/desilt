# desilt

A command line program for macOS that finds caches and, below a folder that is named, build folders in projects, says how much space would really come back, and removes only what the user chooses. Written in Rust. What it does: [README.md](README.md).

## Never remove anything real

This program deletes files, so a careless try costs somebody their data.

- On a developer's machine, run only `scan` and `clean --dry-run` on the real home folder. Never run `desilt clean` there for real. The rules are unlocked, so `desilt clean` on a real home really removes.
- Never run a tool's own cleaning command there either (`uv cache clean`, `uv cache prune`, `npm cache clean`, `pip3 cache purge`, `pnpm store prune`, `go clean`), not even with a variable that points it at a temporary cache. One wrong variable and the real cache is gone.
- On a developer's real folders, too, run only `scan <folder>` and `clean <folder> --dry-run`. The rules about build folders are unlocked too, so `desilt clean <folder>` there really removes them. `--projects <folder>` is the older way to name a folder, and does the same.
- To try `clean`, use `scripts/demo.sh`. It works on a made-up home in `target/demo`, also with the folder `target/demo/home/code`.
- Real removal is tried only on a throwaway GitHub Actions machine.
- Tests never read or write the real home, and remove only what they made themselves.
- Cargo itself removes old downloads from `~/.cargo`. Set `CARGO_CACHE_AUTO_CLEAN_FREQUENCY=never` to prevent that.

## Before each commit

```bash
cargo fmt --all --check
scripts/check-size.sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check licenses sources advisories
```

- Run the tests in the foreground. Started with `&`, they ignore Ctrl-C, and two of them then fail.
- Leave the ignored tests to CI. They make disk images and freshly signed programs, which has upset macOS before.

## Where things are

| Part | Does | Must not |
|---|---|---|
| `crates/core` | Rules, safety checks, evidence about build folders, sizes, the plan | Touch the disk, print |
| `crates/platform` | Reads the disk, finds build folders, asks Git, removes files, runs tools, writes the log | Decide what is removed, print |
| `crates/cli` | Arguments, questions, output | Hold rules of its own about what is safe, remove files |
| `rules/macos/<id>` | One folder per rule about a cache: `rule.toml` and `fixture.toml` | |
| `rules/projects/<id>` | The same per rule about a build folder. It says what shows that a tool made a folder and can make it again, never where to look | |

- Files are removed only in `crates/platform/src/remover.rs`, and programs are started only in `crates/platform/src/tools.rs`. `unsafe` is allowed only in `crates/platform/src/macos/`.
- `scan` and `--dry-run` get only `ReadPorts`, which hold nothing that can change the disk. Keep it so.
- A build folder is removed only with a `Proof`: all evidence asked again right before. The only program run about a project is Git, in the sandbox.
- **When in doubt, do not remove.** Whatever cannot be read, does not match or looks odd leads to a `Hold`.

Read before you change the structure: [architecture](docs/architecture.md), [call flow](docs/call-flow.md), [code conventions](docs/code-conventions.md) with the limits for functions and files.

## Rules

- Every rule needs an official source, and a fixture with what must go and what must stay.
- A new rule has `verified = "pending"`, so it is shown but cannot be cleaned. Only a real trial on a throwaway machine changes that. A rule about build folders says it for each way to make the folder again, and for its `[parts]`.
- Update the table in both `README.md` and `README.vi.md`.
- Do not copy code from Mole (GPL-3.0) or rules from winapp2 (CC-BY-SA-4.0).

## Writing

- English: code, comments, commits, pull requests, text on the screen, `README.md`.
- Vietnamese: `docs/` and `README.vi.md`, which says the same as `README.md`.
- Diagrams in Markdown use Mermaid.
- Say "faster" only with a measurement, the machine and the versions.

## Commits

- [Conventional Commits](https://www.conventionalcommits.org/), one idea each. The body says why. Details: [Git workflow](docs/git-workflow.md).
- `Co-Authored-By` is welcome. No links to AI sessions in commits or pull requests.
- Never commit secrets, private email addresses, paths with a user name, or logs and scan results of a real machine.
- Libraries must be open source, with a license that `deny.toml` allows.
