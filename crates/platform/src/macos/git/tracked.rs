//! Whether something that Git tracks is in one of some folders.
//!
//! Git compares paths byte by byte, but the usual volume of a Mac takes several spellings for one
//! name, and the index may hold another one than the disk. So each name of a path is compared by
//! a key. First the characters of [`STANDS_FOR`] are written as what the volume takes them for.
//! A name that is then all ASCII has its lower case for a key. Every other name, also one that is
//! not UTF-8, has one key that they all share and no name of ASCII can have. The keys are looser
//! than the volume, so they can only find more.
//!
//! The list was tried on APFS of macOS 27.
//!
//! What Git tracks comes as `ls-files --stage` prints it: for each entry its mode, object and
//! stage, a tab and the path.

use std::collections::HashSet;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use desilt_core::ports::PortError;

/// What the volume takes these characters for.
const STANDS_FOR: &[(char, &str)] = &[
    ('\u{df}', "ss"),
    ('\u{1e9e}', "ss"),
    ('\u{17f}', "s"),
    ('\u{37e}', ";"),
    ('\u{1fef}', "`"),
    ('\u{212a}', "k"),
    ('\u{fb00}', "ff"),
    ('\u{fb01}', "fi"),
    ('\u{fb02}', "fl"),
    ('\u{fb03}', "ffi"),
    ('\u{fb04}', "ffl"),
    ('\u{fb05}', "st"),
    ('\u{fb06}', "st"),
];

/// The modes of the entries below which Git does not look: a submodule, and a folder that a
/// sparse index did not open.
const CLOSED: [&[u8]; 2] = [b"160000", b"040000"];

/// The key of every name that is not all ASCII. No name holds a zero.
const OTHER: u8 = 0;

/// The folders that are asked about, as keys of their paths below the repository.
pub(super) struct Folders {
    asked: HashSet<Vec<u8>>,
    /// The folders above them.
    above: HashSet<Vec<u8>>,
}

impl Folders {
    pub(super) fn new<'a>(below: impl Iterator<Item = &'a Path>) -> Folders {
        let mut folders = Folders {
            asked: HashSet::new(),
            above: HashSet::new(),
        };
        below.for_each(|folder| folders.add(folder.as_os_str().as_bytes()));
        folders
    }

    fn add(&mut self, folder: &[u8]) {
        let mut key = Vec::new();
        for name in names(folder) {
            // The repository itself, above the first name, is no folder that could be listed.
            if !key.is_empty() {
                self.above.insert(key.clone());
            }
            push_name(&mut key, name);
        }
        self.asked.insert(key);
    }

    /// Whether an entry of `listed`, each ended by a zero, lies in one of the folders or is
    /// one of them, or is a closed entry above one, which may hold anything. A file or a link
    /// above a folder has nothing below it. An error when a record cannot be read.
    pub(super) fn holds_any(&self, listed: &[u8]) -> Result<bool, PortError> {
        if listed.is_empty() {
            return Ok(false);
        }
        let unreadable = || PortError::Other("what Git lists cannot be read".to_owned());
        let records = listed.strip_suffix(b"\0").ok_or_else(unreadable)?;
        let mut key = Vec::new();
        for record in records.split(|&byte| byte == 0) {
            let entry = Entry::read(record).ok_or_else(unreadable)?;
            if self.holds(&entry, &mut key) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `key` is only room to work in.
    fn holds(&self, entry: &Entry<'_>, key: &mut Vec<u8>) -> bool {
        key.clear();
        for name in names(entry.path) {
            push_name(key, name);
            if self.asked.contains(key.as_slice()) {
                return true;
            }
        }
        CLOSED.contains(&entry.mode) && self.above.contains(key.as_slice())
    }
}

/// One record of the list.
struct Entry<'a> {
    mode: &'a [u8],
    /// Without the `/` that ends the path of a folder.
    path: &'a [u8],
}

impl<'a> Entry<'a> {
    /// Reads `<mode> <object> <stage>`, a tab and the path. `None` when it is not that.
    fn read(record: &'a [u8]) -> Option<Entry<'a>> {
        let tab = record.iter().position(|&byte| byte == b'\t')?;
        let (head, path) = (&record[..tab], &record[tab + 1..]);
        let mut fields = head.split(|&byte| byte == b' ');
        let (mode, object, stage) = (fields.next()?, fields.next()?, fields.next()?);
        let path = path.strip_suffix(b"/").unwrap_or(path);
        let as_expected = fields.next().is_none()
            && mode.len() == 6
            && mode.iter().all(u8::is_ascii_digit)
            // SHA-1 or SHA-256.
            && matches!(object.len(), 40 | 64)
            && object.iter().all(u8::is_ascii_hexdigit)
            && matches!(stage, b"0" | b"1" | b"2" | b"3")
            && !path.is_empty();
        as_expected.then_some(Entry { mode, path })
    }
}

fn names(path: &[u8]) -> impl Iterator<Item = &[u8]> {
    path.split(|&byte| byte == b'/')
}

/// Adds `name` to the key of a path. A `/` goes before it.
fn push_name(key: &mut Vec<u8>, name: &[u8]) {
    key.push(b'/');
    let start = key.len();
    let Ok(name) = std::str::from_utf8(name) else {
        key.push(OTHER);
        return;
    };
    for character in name.chars() {
        let listed = STANDS_FOR.iter().find(|(one, _)| *one == character);
        match listed {
            Some((_, ascii)) => key.extend(ascii.bytes()),
            None if character.is_ascii() => key.push((character as u8).to_ascii_lowercase()),
            None => {
                key.truncate(start);
                key.push(OTHER);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use desilt_core::ports::PortError;

    use super::{Folders, STANDS_FOR};

    /// The record of an entry as `ls-files --stage -z` prints it.
    fn record(mode: &str, path: &[u8]) -> Vec<u8> {
        let head = format!("{mode} {} 0\t", "a".repeat(40));
        [head.as_bytes(), path, b"\0"].concat()
    }

    fn holds(folder: &str, list: &[u8]) -> Result<bool, PortError> {
        Folders::new([Path::new(folder)].into_iter()).holds_any(list)
    }

    /// Whether `listed`, the path of a submodule, which also counts from above, counts for
    /// `folder`.
    fn counts(folder: &str, listed: &[u8]) -> bool {
        holds(folder, &record("160000", listed)).unwrap()
    }

    #[test]
    fn counts_what_lies_in_a_folder_is_it_or_is_above_it() {
        let cases: &[(&str, &str, bool)] = &[
            ("web/dist", "web/dist/kept", true),
            ("web/dist", "web/dist/a/b/kept", true),
            ("web/dist", "web/dist", true),
            // The entry of a submodule, below which Git does not look.
            ("vendor/part/target", "vendor/part", true),
            ("vendor/part/target", "vendor", true),
            ("web/dist", "web/dist2/kept", false),
            ("web/dist2", "web/dist/kept", false),
            ("web/dist", "web/other", false),
            ("web/dist", "api/web/dist/kept", false),
            ("web/dist", "dist/kept", false),
            ("web/dist", "web-dist", false),
            ("web/dist", "webdist/kept", false),
        ];
        for &(folder, listed, expected) in cases {
            assert_eq!(
                counts(folder, listed.as_bytes()),
                expected,
                "{folder} {listed}"
            );
        }
    }

    #[test]
    fn takes_every_spelling_that_the_disk_takes_for_one_name() {
        let cases: &[(&str, &str, bool)] = &[
            ("Apps/web/dist", "apps/web/dist/kept", true),
            ("apps/web/dist", "APPS/Web/Dist/kept", true),
            ("Stra\u{df}e/dist", "strasse/dist/kept", true),
            ("strasse/dist", "STRA\u{1e9e}E/dist/kept", true),
            ("\u{fb01}les/dist", "files/dist/kept", true),
            // The same two marks in either order.
            ("e\u{483}\u{323}/dist", "e\u{323}\u{483}/dist/kept", true),
            // ế composed, half composed (ê and a mark) and decomposed (e and two marks).
            ("Vi\u{1ebf}t/dist", "Vi\u{ea}\u{301}t/dist/kept", true),
            ("Vi\u{1ebf}t/dist", "Vie\u{302}\u{301}t/dist/kept", true),
            ("Vie\u{302}\u{301}t/dist", "vi\u{1ec0}t/dist/kept", true),
            ("Vi\u{ea}\u{301}t/dist", "Vie\u{302}\u{301}t", true),
            // Names outside of ASCII are not told apart, but still take their place in a path.
            ("donn\u{e9}es/dist", "other-\u{fc}/dist/kept", true),
            ("\u{e9}/dist", "dist/kept", false),
            ("a/\u{e9}/dist", "a/dist/kept", false),
            ("Vi\u{1ebf}t/dist", "Viet/dist/kept", false),
        ];
        for &(folder, listed, expected) in cases {
            assert_eq!(
                counts(folder, listed.as_bytes()),
                expected,
                "{folder} {listed}"
            );
        }
    }

    #[test]
    fn takes_a_name_that_is_not_utf_8_for_one_outside_of_ascii() {
        assert!(counts("caf\u{e9}/dist", b"caf\xe9/dist/kept"));
        assert!(!counts("cafe/dist", b"caf\xe9/dist/kept"));
    }

    /// Ties the list to what the volume does, which the comparison rests on.
    #[test]
    fn the_volume_takes_the_listed_characters_for_their_ascii_spellings() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("case"), "").unwrap();
        assert!(
            fs::symlink_metadata(temp.path().join("CASE")).is_ok(),
            "this test needs a volume that ignores case, and this one does not"
        );
        assert_eq!(STANDS_FOR.len(), 13);
        for &(character, ascii) in STANDS_FOR {
            let code = u32::from(character);
            // A folder each, as two of them stand for the same letters.
            let folder = temp.path().join(format!("{code:x}"));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join(character.to_string()), "").unwrap();
            let found = fs::symlink_metadata(folder.join(ascii));
            assert!(found.is_ok(), "U+{code:04X} is not {ascii}: {found:?}");
        }
    }

    #[test]
    fn looks_at_every_path_of_the_list() {
        let folders = ["a/dist", "b/dist"];
        let folders = Folders::new(folders.iter().map(Path::new));

        let listed = |paths: [&str; 2]| {
            let records = paths.map(|path| record("100644", path.as_bytes()));
            folders.holds_any(&records.concat())
        };

        assert_eq!(listed(["src/main", "b/dist/kept"]), Ok(true));
        assert_eq!(listed(["src/main", "b/src"]), Ok(false));
        assert_eq!(folders.holds_any(b""), Ok(false));
    }

    #[test]
    fn takes_only_a_closed_entry_above_a_folder_for_something_in_it() {
        let cases = [
            ("160000", "a/b", true),
            ("040000", "a/b/", true),
            ("040000", "a/", true),
            ("100644", "a/b", false),
            ("100755", "a", false),
            ("120000", "a/b", false),
            // In the folder, or the folder itself, anything counts.
            ("100644", "a/b/dist", true),
            ("120000", "a/b/dist", true),
            ("040000", "a/b/dist/", true),
            ("040000", "a/b/dist/sub/", true),
            ("040000", "a/c/", false),
        ];
        for (mode, path, expected) in cases {
            let held = holds("a/b/dist", &record(mode, path.as_bytes()));
            assert_eq!(held, Ok(expected), "{mode} {path}");
        }
    }

    #[test]
    fn fails_on_a_record_that_it_cannot_read() {
        let object = "a".repeat(40);
        let broken = [
            format!("100644 {object} 0 src\0"),
            format!("100644 {object}\tsrc\0"),
            format!("100644 {object} 0 more\tsrc\0"),
            format!("10064 {object} 0\tsrc\0"),
            format!("100644 {object} 4\tsrc\0"),
            "100644 abc 0\tsrc\0".to_owned(),
            format!("100644 {object} 0\t\0"),
            // Cut off before its end.
            format!("100644 {object} 0\tsrc"),
            "src\0".to_owned(),
            "\0".to_owned(),
        ];
        for list in broken {
            let held = holds("dist", list.as_bytes());
            assert!(
                matches!(held, Err(PortError::Other(_))),
                "{list:?}: {held:?}"
            );
        }
    }
}
