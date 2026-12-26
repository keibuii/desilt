//! Judges what was read about a build folder. Never touches the disk itself.

use std::ffi::OsStr;
use std::path::Path;

use crate::ports::{Named, NamedKind};
use crate::rule::{FolderSigns, Sign, SignKind, level_matches};

/// Whether `signs` are about a folder called `name` in `parent`, which holds `beside`.
pub fn is_candidate(signs: &FolderSigns, name: &OsStr, parent: &Path, beside: &[Named]) -> bool {
    let holds = |group: &Vec<Sign>| group.iter().any(|sign| is_beside(sign, parent, beside));
    signs.names.iter().any(|known| is_spelled(known, name)) && signs.beside.iter().all(holds)
}

/// Whether a folder that holds `inside` has a mark of the tool that `signs` are about. A rule
/// without marks asks for none.
pub fn holds_a_mark(signs: &FolderSigns, inside: &[Named]) -> bool {
    let is_inside = |mark: &Sign| inside.iter().any(|named| is_named_by(mark, named));
    signs.marks.is_empty() || signs.marks.iter().any(is_inside)
}

/// Whether what `sign` asks for is in the listing of `parent`.
fn is_beside(sign: &Sign, parent: &Path, beside: &[Named]) -> bool {
    let is_within = sign.within.as_deref().is_none_or(|within| {
        let name = parent.file_name();
        name.is_some_and(|name| name == within)
    });
    is_within && beside.iter().any(|named| is_named_by(sign, named))
}

/// Whether `named` has the name and the kind that `sign` asks for. A link is neither of the
/// kinds.
fn is_named_by(sign: &Sign, named: &Named) -> bool {
    let kind = match sign.kind {
        SignKind::File => NamedKind::File,
        SignKind::Folder => NamedKind::Folder,
    };
    named.kind == kind && is_spelled(&sign.pattern, &named.name)
}

/// [`level_matches`], but with the case of the letters as well: a name spelled otherwise than
/// the tool spells it may not be the tool's.
fn is_spelled(pattern: &str, name: &OsStr) -> bool {
    let beginning = pattern.strip_suffix('*').unwrap_or(pattern);
    level_matches(pattern, name) && name.as_encoded_bytes().starts_with(beginning.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARENT: &str = "/Users/u/code/app";

    fn sign(within: Option<&str>, pattern: &str, kind: SignKind) -> Sign {
        Sign {
            within: within.map(str::to_owned),
            pattern: pattern.to_owned(),
            kind,
        }
    }

    fn signs(names: &[&str], beside: Vec<Vec<Sign>>) -> FolderSigns {
        FolderSigns {
            names: names.iter().map(|name| (*name).to_owned()).collect(),
            beside,
            marks: Vec::new(),
            known: None,
        }
    }

    fn named(name: &str, kind: NamedKind) -> Named {
        Named {
            name: name.into(),
            kind,
        }
    }

    fn file(name: &str) -> Named {
        named(name, NamedKind::File)
    }

    fn folder(name: &str) -> Named {
        named(name, NamedKind::Folder)
    }

    /// `node_modules` beside `package.json`, and beside `app` or `src`.
    fn node_modules() -> FolderSigns {
        let package = vec![sign(None, "package.json", SignKind::File)];
        let sources = vec![
            sign(None, "app", SignKind::Folder),
            sign(None, "src", SignKind::Folder),
        ];
        signs(&["node_modules"], vec![package, sources])
    }

    fn is_modules(name: &str, beside: &[Named]) -> bool {
        is_candidate(&node_modules(), name.as_ref(), Path::new(PARENT), beside)
    }

    fn both() -> Vec<Named> {
        vec![file("package.json"), folder("app")]
    }

    #[test]
    fn takes_a_name_with_every_group_beside_it() {
        assert!(is_modules("node_modules", &both()));
        let other = [folder("src"), file("README.md"), file("package.json")];
        assert!(is_modules("node_modules", &other));
    }

    #[test]
    fn asks_for_one_of_each_group() {
        assert!(is_modules("node_modules", &both()));
        assert!(!is_modules("node_modules", &[]));
        assert!(!is_modules("node_modules", &[file("package.json")]));
        assert!(!is_modules("node_modules", &[folder("app")]));
        assert!(!is_modules("modules", &both()));
    }

    #[test]
    fn takes_a_name_that_needs_nothing_beside_it() {
        let venv = signs(&[".venv", "venv"], Vec::new());
        let parent = Path::new(PARENT);

        assert!(is_candidate(&venv, "venv".as_ref(), parent, &[]));
        assert!(!is_candidate(&venv, "env".as_ref(), parent, &[]));
    }

    #[test]
    fn does_not_take_a_link_or_the_wrong_kind_for_a_sign() {
        assert!(is_modules("node_modules", &both()));
        for package in [NamedKind::Other, NamedKind::Folder] {
            let beside = [named("package.json", package), folder("app")];
            assert!(!is_modules("node_modules", &beside), "{package:?}");
        }
        for app in [NamedKind::Other, NamedKind::File] {
            let beside = [file("package.json"), named("app", app)];
            assert!(!is_modules("node_modules", &beside), "{app:?}");
        }
    }

    #[test]
    fn counts_a_sign_with_a_parent_only_in_a_folder_so_called() {
        let properties = sign(Some("project"), "build.properties", SignKind::File);
        let sbt = signs(&["target"], vec![vec![properties]]);
        let beside = [file("build.properties")];
        let is_target = |parent: &str| {
            let parent = Path::new(parent);
            is_candidate(&sbt, "target".as_ref(), parent, &beside)
        };

        assert!(is_target("/Users/u/code/app/project"));
        assert!(!is_target(PARENT));
        assert!(!is_target("/Users/u/code/Project"));
        assert!(!is_target("/"));
    }

    #[test]
    fn compares_names_with_their_case() {
        assert!(is_modules("node_modules", &both()));
        assert!(!is_modules("Node_Modules", &both()));
        let beside = [file("Package.json"), folder("app")];
        assert!(!is_modules("node_modules", &beside));
    }

    #[test]
    fn takes_a_pattern_for_the_names_it_stands_for() {
        let scala = sign(None, "scala-*", SignKind::Folder);
        let rule = signs(&["target"], vec![vec![scala]]);
        let is_target = |name: &str| {
            let beside = [folder(name)];
            is_candidate(&rule, "target".as_ref(), Path::new(PARENT), &beside)
        };

        assert!(is_target("scala-3"));
        assert!(!is_target("scala-"));
        assert!(!is_target("Scala-3"));
    }

    /// `target` with the marks of sbt.
    fn sbt_target() -> FolderSigns {
        let marks = vec![
            sign(None, "streams", SignKind::Folder),
            sign(None, "scala-*", SignKind::Folder),
            sign(None, "sbt.lock", SignKind::File),
        ];
        FolderSigns {
            marks,
            ..signs(&["target"], Vec::new())
        }
    }

    #[test]
    fn one_mark_inside_is_enough() {
        for mark in [folder("streams"), folder("scala-3"), file("sbt.lock")] {
            let inside = [file("notes.txt"), mark];
            assert!(holds_a_mark(&sbt_target(), &inside), "{inside:?}");
        }
    }

    #[test]
    fn does_not_take_anything_else_for_a_mark() {
        assert!(!holds_a_mark(&sbt_target(), &[]));
        for other in [
            folder("samples"),
            folder("Streams"),
            file("streams"),
            named("streams", NamedKind::Other),
            named("sbt.lock", NamedKind::Other),
            folder("scala-"),
        ] {
            let inside = [other];
            assert!(!holds_a_mark(&sbt_target(), &inside), "{inside:?}");
        }
    }

    #[test]
    fn asks_for_no_mark_when_the_rule_has_none() {
        assert!(holds_a_mark(&node_modules(), &[]));
        assert!(holds_a_mark(&node_modules(), &[file("notes.txt")]));
    }
}
