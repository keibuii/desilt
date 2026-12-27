//! How a process was run, as macOS keeps it: its path, its arguments and its environment.

use std::ffi::OsStr;
use std::iter;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::folders;

/// The one variable of an environment that is read. The `python` of a framework build, as those
/// of Homebrew, python.org and Apple are, starts `Python.app` in its own place with that path
/// as argument 0, and only keeps in this variable how it was run: CPython, `Mac/Tools/pythonw.c`.
/// So a python run from an environment in a cache shows the cache nowhere else.
const LAUNCHER: &[u8] = b"__PYVENV_LAUNCHER__=";

/// What `KERN_PROCARGS2` tells about how a process was run.
#[derive(Debug, PartialEq)]
pub(crate) struct CommandLine<'a> {
    /// The path of the executable as it was run, with its links not followed.
    pub path: &'a [u8],
    pub arguments: Vec<&'a [u8]>,
    /// All that follows the path: the arguments and then the environment.
    after_path: &'a [u8],
}

impl<'a> CommandLine<'a> {
    /// The values of [`LAUNCHER`]. Looked for among the arguments too, as where they end is not
    /// certain.
    fn launchers(&self) -> impl Iterator<Item = &'a [u8]> {
        let entries = self.after_path.split(|&byte| byte == 0);
        entries.filter_map(|entry| entry.strip_prefix(LAUNCHER))
    }

    /// The paths it was run by: its own, and that of a framework python.
    fn run_paths(&self) -> impl Iterator<Item = &'a [u8]> {
        iter::once(self.path).chain(self.launchers())
    }

    /// Whether where it leads depends on the current folder of the program.
    pub fn has_relative_paths(&self) -> bool {
        let given = self.arguments.iter().flat_map(|one| paths_in(one));
        let mut paths = self.run_paths().chain(given);
        paths.any(|path| !path.starts_with(b"/"))
    }

    /// Whether the path it was run by leads into one of `folders`, from the folder `current`.
    ///
    /// A link in the folder that leads out of it shows here, whatever the arguments became.
    /// Test: sees_a_program_by_the_path_it_was_run_from.
    pub fn was_run_from(&self, folders: &[PathBuf], current: &Path) -> bool {
        self.run_paths().any(|path| {
            folders::lies_in(Path::new(OsStr::from_bytes(path)), folders)
                || folders::lies_in(&folders::seen_from(current, path), folders)
        })
    }

    /// Whether an argument leads into one of `folders`: it holds the whole path of one, or what
    /// may be a path in it leads there from the folder `current`. The first one counts too, though
    /// it is mostly the name of the program: where the arguments begin is not certain.
    pub fn leads_into(&self, folders: &[PathBuf], current: &Path) -> bool {
        let leads = |path| folders::lies_in(&folders::seen_from(current, path), folders);
        let mut arguments = self.arguments.iter();
        arguments.any(|one| folders::names_one_of(one, folders) || paths_in(one).any(leads))
    }
}

/// What of an argument may be a path: all of it when it is no option, and what follows its first
/// `=`, as in `--prefix=app`. Of both also each part between `:`, as in a class path.
fn paths_in(argument: &[u8]) -> impl Iterator<Item = &[u8]> {
    let whole = (!argument.starts_with(b"-")).then_some(argument);
    let sign = argument.iter().position(|&byte| byte == b'=');
    let value = sign.map(|sign| &argument[sign + 1..]);
    let texts = whole.into_iter().chain(value);
    let paths = texts.flat_map(|text| iter::once(text).chain(text.split(|&byte| byte == b':')));
    paths.filter(|path| !path.is_empty())
}

/// Reads what `KERN_PROCARGS2` returns: the count, the path of the executable,
/// zeros up to the first argument, then each argument with a zero after it. The environment
/// follows. `None` when the layout is not that.
///
/// A program may write over this area, as `node` does for `process.title`, so the count is only
/// an upper limit.
///
/// Some of the environment can be counted as arguments, which only holds more caches. An empty
/// first argument is taken for padding, so the count reaches one entry further. A title that
/// fills the whole area has a single zero after it, and then the environment.
pub(crate) fn parse(raw: &[u8]) -> Option<CommandLine<'_>> {
    let (count, rest) = raw.split_first_chunk()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).unwrap_or(0);
    let path_end = rest.iter().position(|&byte| byte == 0)?;
    let (path, rest) = rest.split_at(path_end);
    let start = rest.iter().position(|&byte| byte != 0);
    let arguments = start.map_or(&[][..], |start| &rest[start..]);
    let each = arguments.split_inclusive(|&byte| byte == 0);
    let without_zero = each.map(|one| one.strip_suffix(b"\0").unwrap_or(one));
    Some(CommandLine {
        path,
        arguments: without_zero.take(count).collect(),
        after_path: rest,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Arguments as KERN_PROCARGS2 lays them out, with an environment after them.
    pub(crate) fn laid_out(path: &str, arguments: &[&str]) -> Vec<u8> {
        let mut raw = (arguments.len() as i32).to_ne_bytes().to_vec();
        raw.extend(path.as_bytes());
        raw.extend(b"\0\0\0\0");
        for argument in arguments {
            raw.extend(argument.as_bytes());
            raw.push(0);
        }
        raw.extend(b"npm=environment\0VIRTUAL_ENV=/env/only\0");
        raw
    }

    #[test]
    fn does_not_trust_the_argument_count() {
        for count in [i32::MAX, -1, 0] {
            let mut buffer = laid_out("/x/node", &["node", "/x/npm"]);
            buffer[..4].copy_from_slice(&count.to_ne_bytes());
            let found = parse(&buffer).unwrap().arguments;
            assert!(found.len() <= 6, "{count}: {found:?}");
        }
        for broken in [&b""[..], b"\x01\0\0", b"\x01\0\0\0no end"] {
            assert_eq!(parse(broken), None);
        }
        let bare = CommandLine {
            path: b"/bin/x",
            arguments: Vec::new(),
            after_path: b"\0\0",
        };
        assert_eq!(parse(b"\x05\0\0\0/bin/x\0\0"), Some(bare));
    }

    // Padding and an empty first argument look alike, so the count reaches one entry further.
    #[test]
    fn counts_an_entry_of_the_environment_after_an_empty_first_argument() {
        let line = laid_out("/x/node", &["", "x"]);
        let found = parse(&line).unwrap().arguments;
        assert_eq!(found, [&b"x"[..], b"npm=environment"]);
    }
}
