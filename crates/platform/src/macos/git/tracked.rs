//! Whether something that Git tracks is in one of some folders.
//!
//! Git compares paths byte by byte, but the usual volume of a Mac takes several spellings for one
//! name: any case, and a composed letter as a letter and its marks. The index may hold another
//! spelling than the disk, as after a rename that came in with a pull. So each name is compared
//! by a key that all its spellings share: ASCII letters in lower case, every character outside
//! of ASCII left out, and so is an ASCII character directly before a combining mark of U+0300 to
//! U+036F, as `é` is one character, or `e` and a mark. Bytes that are not UTF-8 count as outside
//! of ASCII. The keys are looser than the volume, so they can only find more.
//!
//! Not covered are the rare characters outside of ASCII that the volume may take for ASCII ones,
//! such as the Kelvin sign for `k`, the long s for `s`, the Greek question mark for `;`, or `ß`
//! and ligatures for two letters.

use std::collections::HashSet;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The marks that turn the ASCII character before them into another one.
const COMBINING: std::ops::RangeInclusive<char> = '\u{300}'..='\u{36f}';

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

    /// Whether a path of `listed`, each ended by a zero, lies in one of the folders, is one of
    /// them, or is above one: the entry of a submodule, below which Git does not look.
    pub(super) fn holds_any(&self, listed: &[u8]) -> bool {
        let mut key = Vec::new();
        let mut paths = listed.split(|&byte| byte == 0);
        paths.any(|path| !path.is_empty() && self.holds(path, &mut key))
    }

    /// `key` is only room to work in.
    fn holds(&self, path: &[u8], key: &mut Vec<u8>) -> bool {
        key.clear();
        for name in names(path) {
            push_name(key, name);
            if self.asked.contains(key.as_slice()) {
                return true;
            }
        }
        self.above.contains(key.as_slice())
    }
}

fn names(path: &[u8]) -> impl Iterator<Item = &[u8]> {
    path.split(|&byte| byte == b'/')
}

/// Adds `name` to the key of a path. A `/` goes before it, so that a name of which nothing is
/// left still counts as one.
fn push_name(key: &mut Vec<u8>, name: &[u8]) {
    key.push(b'/');
    let mut after_ascii = false;
    for chunk in name.utf8_chunks() {
        for character in chunk.valid().chars() {
            if character.is_ascii() {
                key.push((character as u8).to_ascii_lowercase());
            } else if after_ascii && COMBINING.contains(&character) {
                key.pop();
            }
            after_ascii = character.is_ascii();
        }
        after_ascii &= chunk.invalid().is_empty();
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Folders;

    /// Whether `listed`, one path that Git tracks, counts for `folder`.
    fn counts(folder: &str, listed: &[u8]) -> bool {
        let list = [listed, b"\0"].concat();
        Folders::new([Path::new(folder)].into_iter()).holds_any(&list)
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
            // ế composed, half composed (ê and a mark) and decomposed (e and two marks).
            ("Vi\u{1ebf}t/dist", "Vi\u{ea}\u{301}t/dist/kept", true),
            ("Vi\u{1ebf}t/dist", "Vie\u{302}\u{301}t/dist/kept", true),
            ("Vie\u{302}\u{301}t/dist", "vi\u{1ec0}t/dist/kept", true),
            ("Vi\u{ea}\u{301}t/dist", "Vie\u{302}\u{301}t", true),
            // A name of which nothing is left is still a name of the path.
            ("\u{e9}/dist", "\u{c9}/dist/kept", true),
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
    fn takes_bytes_that_are_not_utf_8_for_characters_outside_of_ascii() {
        assert!(counts("caf\u{e9}/dist", b"caf\xe9/dist/kept"));
        assert!(!counts("cafe/dist", b"caf\xe9/dist/kept"));
    }

    #[test]
    fn looks_at_every_path_of_the_list() {
        let folders = ["a/dist", "b/dist"];
        let folders = Folders::new(folders.iter().map(Path::new));

        assert!(folders.holds_any(b"src/main\0b/dist/kept\0"));
        assert!(!folders.holds_any(b"src/main\0b/src\0"));
        assert!(!folders.holds_any(b""));
    }
}
