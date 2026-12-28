//! Judges by names whether a tool made a folder and can make it again. Never touches the disk
//! itself.
//!
//! A name counts only with its case and for what it is on the disk: a link stands for nothing.
//! When something is missing, unknown or cannot be read, the folder is held.

mod above;
mod parts;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::slice;

use crate::checks::git_hold;
use crate::guard::Refusal;
use crate::ports::{Named, NamedKind, PortError, ReadPorts};
use crate::rule::{
    Evidence, FolderSigns, Known, ProjectRule, Recipe, Sign, SignKind, Verified, level_matches,
};
use crate::survey::Hold;

pub(crate) use above::Above;
pub(crate) use parts::{find_parts, prove_part};

/// What Finder leaves in any folder that it shows. It may be in a build folder of every rule.
pub const LEFT_BY_FINDER: &str = ".DS_Store";

/// That all evidence for one build folder was there when it was asked for anew, right before a
/// removal. [`clear_build_folder`](crate::guard::clear_build_folder) takes it, so nothing
/// clears a folder that nobody asked about.
///
/// A proof about a part of a build folder is good for that part alone, and not for the folder.
///
/// Only the check right before a removal makes one, and no other crate can:
///
/// ```compile_fail
/// use std::path::PathBuf;
/// use desilt_core::evidence::Proof;
/// let folder = PathBuf::from("/Users/u/code/app/target");
/// let forged = Proof { folder };
/// ```
///
/// ```compile_fail
/// use desilt_core::evidence::{Proof, prove};
/// ```
///
/// The type alone can be named:
///
/// ```
/// use desilt_core::evidence::Proof;
/// ```
///
/// One proof is good for one clearance:
///
/// ```compile_fail
/// use desilt_core::evidence::Proof;
/// use desilt_core::guard::{ApprovedPath, PathFacts, Policy, clear_build_folder};
/// fn clear(approved: &ApprovedPath, fresh: PathFacts, proof: Proof, policy: &Policy) {
///     let _ = clear_build_folder(approved, fresh.clone(), proof, policy);
///     let _ = clear_build_folder(approved, fresh, proof, policy);
/// }
/// ```
///
/// ```
/// use desilt_core::evidence::Proof;
/// use desilt_core::guard::{ApprovedPath, PathFacts, Policy, clear_build_folder};
/// fn clear(approved: &ApprovedPath, fresh: PathFacts, proof: Proof, policy: &Policy) {
///     let _ = clear_build_folder(approved, fresh, proof, policy);
/// }
/// ```
#[derive(Debug)]
pub struct Proof {
    folder: PathBuf,
}

impl Proof {
    /// Whether this is about the folder at `path`.
    pub(crate) fn is_about(&self, path: &Path) -> bool {
        self.folder == path
    }
}

#[cfg(test)]
impl Proof {
    /// For the tests of the guard, which cannot ask for evidence.
    pub(crate) fn about(folder: &str) -> Proof {
        Proof {
            folder: PathBuf::from(folder),
        }
    }
}

/// Asks for all evidence about one build folder anew: the names in and around it, a way to make
/// it again that was tried, the records above its project, and Git. Nothing that was asked before
/// is taken, not even which repository the folder is in.
///
/// Only `rule` is asked about, the one that the scan chose. A folder that another tool took over
/// since then has lost the mark of this one, or holds something foreign to it. Where one rule is
/// about several tools, the command tells them apart: it has to be that of `shown`, as the user
/// agreed to what has to be run afterwards too.
pub(crate) fn prove(
    rule: &ProjectRule,
    shown: &Recipe,
    folder: &Path,
    read: &ReadPorts<'_>,
) -> Result<Proof, Hold> {
    // The rule is not about it any more.
    let changed = || Hold::Refused(Refusal::ChangedSinceScan);
    let judged = judge(slice::from_ref(rule), folder, read).ok_or_else(changed)?;
    confirm(judged, shown, folder, read)?;
    Ok(Proof {
        folder: folder.to_owned(),
    })
}

/// Everything that is asked about `folder` once its names were judged.
fn confirm(
    judged: Judged<'_>,
    shown: &Recipe,
    folder: &Path,
    read: &ReadPorts<'_>,
) -> Result<(), Hold> {
    if let Some(hold) = judged.hold {
        return Err(hold);
    }
    if judged.recipe.map(|recipe| &recipe.command) != Some(&shown.command) {
        return Err(Hold::WayBackChanged);
    }
    let folder = folder.to_owned();
    let repository = read.git.repository_of(&folder).map_err(Hold::GitUnknown)?;
    let Some(repository) = repository else {
        return Ok(());
    };
    let hold = Above::new(read).hold(&judged, &folder, &repository);
    let ask_git = || git_hold(&repository, slice::from_ref(&folder), read);
    hold.or_else(ask_git).map_or(Ok(()), Err)
}

/// What the names in and around a build folder say about it.
pub(crate) struct Judged<'r> {
    pub rule: &'r ProjectRule,
    /// The way to make it again that counts. Next to [`Hold::NotVerified`], one that nobody has
    /// tried but that would do, to be shown and not to be relied on.
    pub recipe: Option<&'r Recipe>,
    /// `None` when all of this evidence is there.
    pub hold: Option<Hold>,
}

/// `None` when no rule is about the folder.
pub(crate) fn judge<'r>(
    rules: &'r [ProjectRule],
    folder: &Path,
    read: &ReadPorts<'_>,
) -> Option<Judged<'r>> {
    let Beside { about, listing } = look_beside(rules, folder, read)?;
    let first = *about.first()?;
    let listings = listing.and_then(|beside| Ok((beside, read.projects.entries(folder)?)));
    let (beside, inside) = match listings {
        Ok(listings) => listings,
        Err(error) => return Some(held(first, Hold::Unreadable(error))),
    };
    let mut marked = about.into_iter();
    let Some(rule) = marked.find(|rule| holds_a_mark(&rule.folder, &inside)) else {
        return Some(held(first, Hold::NoMark));
    };
    let foreign = match find_foreign(&rule.folder, folder, &inside, read) {
        Ok(foreign) => foreign.map(Hold::Foreign),
        Err(error) => Some(Hold::Unreadable(error)),
    };
    Some(match foreign {
        Some(hold) => held(rule, hold),
        None => weigh_recipes(rule, folder, &beside, &inside),
    })
}

/// The rule to call a folder by when it is held before anything in it is looked at. `None` when
/// no rule is about the folder.
pub(crate) fn rule_about<'r>(
    rules: &'r [ProjectRule],
    folder: &Path,
    read: &ReadPorts<'_>,
) -> Option<&'r ProjectRule> {
    let beside = look_beside(rules, folder, read)?;
    beside.about.first().copied()
}

/// Whether a rule is about `folder`, and the folder has a mark of that rule's tool.
pub(crate) fn is_build_folder(
    rules: &[ProjectRule],
    folder: &Path,
    read: &ReadPorts<'_>,
) -> Result<bool, PortError> {
    let Some(Beside { about, listing }) = look_beside(rules, folder, read) else {
        return Ok(false);
    };
    listing?;
    if about.is_empty() {
        return Ok(false);
    }
    let inside = read.projects.entries(folder)?;
    let is_marked = |rule: &&ProjectRule| holds_a_mark(&rule.folder, &inside);
    Ok(about.iter().any(is_marked))
}

/// What is beside a folder.
struct Beside<'r> {
    /// The rules that are about the folder, in their order. When the listing failed, all that
    /// know its name.
    about: Vec<&'r ProjectRule>,
    listing: Result<Vec<Named>, PortError>,
}

/// `None`, without a look, when no rule knows the name of the folder.
fn look_beside<'r>(
    rules: &'r [ProjectRule],
    folder: &Path,
    read: &ReadPorts<'_>,
) -> Option<Beside<'r>> {
    let (name, parent) = (folder.file_name()?, folder.parent()?);
    let knows_it = |rule: &&ProjectRule| is_called(&rule.folder, name);
    let mut about: Vec<_> = rules.iter().filter(knows_it).collect();
    if about.is_empty() {
        return None;
    }
    let listing = read.projects.entries(parent);
    if let Ok(beside) = &listing {
        about.retain(|rule| is_candidate(&rule.folder, name, parent, beside));
    }
    Some(Beside { about, listing })
}

fn held(rule: &ProjectRule, hold: Hold) -> Judged<'_> {
    Judged {
        rule,
        recipe: None,
        hold: Some(hold),
    }
}

/// The first entry of `folder`, in the order of their names, that its tool is not known to make.
fn find_foreign(
    signs: &FolderSigns,
    folder: &Path,
    inside: &[Named],
    read: &ReadPorts<'_>,
) -> Result<Option<String>, PortError> {
    let Some(known) = &signs.known else {
        return Ok(None);
    };
    let mut foreign = Vec::new();
    for entry in inside.iter().filter(|entry| !is_known(known, entry)) {
        foreign.extend(find_foreign_in(known, folder, entry, read)?);
    }
    Ok(foreign.into_iter().min())
}

fn is_known(known: &Known, entry: &Named) -> bool {
    is_file(entry, LEFT_BY_FINDER) || known.entries.iter().any(|sign| is_named_by(sign, entry))
}

/// What is foreign about `entry`, whose name alone does not say that the tool made it. `None` when
/// it is a folder that directly holds something which only the tool puts there, or one that holds
/// parts that are known of it and nothing else.
fn find_foreign_in(
    known: &Known,
    folder: &Path,
    entry: &Named,
    read: &ReadPorts<'_>,
) -> Result<Option<String>, PortError> {
    let name = entry.name.to_string_lossy();
    let is_within = |within: &String| entry.name == **within;
    let is_of_entry = |sign: &&Sign| sign.within.as_ref().is_some_and(is_within);
    let parts: Vec<&Sign> = known.parts.iter().filter(is_of_entry).collect();
    let says_nothing = parts.is_empty() && known.folders_with.is_empty();
    if entry.kind != NamedKind::Folder || says_nothing {
        return Ok(Some(name.into_owned()));
    }
    let inside = read.projects.entries(&folder.join(&entry.name))?;
    let is_there = |sign: &Sign| is_among(sign, &inside);
    if known.folders_with.iter().any(is_there) {
        return Ok(None);
    }
    let is_part = |named: &&Named| parts.iter().any(|sign| is_named_by(sign, named));
    let (made, others): (Vec<&Named>, Vec<&Named>) = inside
        .iter()
        .filter(|named| !is_file(named, LEFT_BY_FINDER))
        .partition(is_part);
    if parts.is_empty() || (made.is_empty() && others.is_empty()) {
        return Ok(Some(name.into_owned()));
    }
    let first = others
        .iter()
        .map(|named| named.name.to_string_lossy())
        .min();
    Ok(first.map(|other| format!("{name}/{other}")))
}

/// Looks for a way to make `folder` again. Only one that was tried counts, and none when another
/// tool could have filled the folder as well: the command of the wrong one may fail.
fn weigh_recipes<'r>(
    rule: &'r ProjectRule,
    folder: &Path,
    beside: &[Named],
    inside: &[Named],
) -> Judged<'r> {
    let is_beside = |name: &String| beside.iter().any(|named| is_file(named, name));
    let recorded =
        |recipe: &&Recipe| makes(recipe, folder) && recipe.file.as_ref().is_none_or(is_beside);
    let recorded: Vec<&Recipe> = rule.again.iter().filter(recorded).collect();
    if recorded.is_empty() {
        return held(rule, Hold::NoRecord);
    }
    let would_do = |recipe: &&Recipe| filled(recipe, rule, inside);
    let would_do: Vec<&Recipe> = recorded.into_iter().filter(would_do).collect();
    let Some(&first) = would_do.first() else {
        return held(rule, Hold::OtherRecord);
    };
    if are_of_several_tools(rule, folder, beside, inside) {
        return held(rule, Hold::SeveralRecords);
    }
    let tried = would_do
        .into_iter()
        .find(|recipe| was_tried(&recipe.evidence));
    Judged {
        rule,
        hold: tried.is_none().then_some(Hold::NotVerified),
        recipe: tried.or(Some(first)),
    }
}

/// Whether `inside` speaks for `recipe` as the one of `rule` that filled the folder: its mark is
/// there. One without a mark leaves nothing to look for, so no mark of another may be there.
fn filled(recipe: &Recipe, rule: &ProjectRule, inside: &[Named]) -> bool {
    if let Some(mark) = &recipe.mark {
        return is_among(mark, inside);
    }
    let mut marks = rule.again.iter().filter_map(|other| other.mark.as_ref());
    !marks.any(|mark| may_have(&mark.pattern, inside))
}

/// Whether ways with different commands could have filled `folder`, out of those that are recorded
/// beside it. One without a mark always could: when it takes the place of another tool, the mark
/// of that one may stay. As nothing inside speaks for such a way, it has to be the only one beside
/// the folder: the other tool may have left no mark. Whether a way was tried says nothing about it.
fn are_of_several_tools(
    rule: &ProjectRule,
    folder: &Path,
    beside: &[Named],
    inside: &[Named],
) -> bool {
    let is_recorded = |way: &&Recipe| {
        let file = way.file.as_ref();
        makes(way, folder) && file.is_none_or(|file| may_have(file, beside))
    };
    let recorded: Vec<&Recipe> = rule.again.iter().filter(is_recorded).collect();
    let is_any_unmarked = recorded.iter().any(|way| way.mark.is_none());
    let could_have = |way: &&&Recipe| {
        let mut mark = way.mark.iter();
        is_any_unmarked || mark.any(|mark| may_have(&mark.pattern, inside))
    };
    let mut commands = recorded.iter().filter(could_have).map(|way| &way.command);
    let first = commands.next();
    commands.any(|command| Some(command) != first)
}

/// Whether the listing may have the record or the mark of another tool. The spelling and the kind
/// do not matter, as nothing is taken for granted from it.
fn may_have(name: &str, listing: &[Named]) -> bool {
    listing.iter().any(|named| level_matches(name, &named.name))
}

/// Whether what the command makes is called like `folder`.
fn makes(recipe: &Recipe, folder: &Path) -> bool {
    let made = recipe.folder.as_ref();
    made.is_none_or(|made| folder.file_name() == Some(OsStr::new(made)))
}

fn was_tried(evidence: &Evidence) -> bool {
    match evidence.verified {
        Verified::On(_) => true,
        Verified::Pending => false,
    }
}

/// Whether `signs` are about a folder called `name` in `parent`, which holds `beside`.
pub fn is_candidate(signs: &FolderSigns, name: &OsStr, parent: &Path, beside: &[Named]) -> bool {
    let holds = |group: &Vec<Sign>| group.iter().any(|sign| is_beside(sign, parent, beside));
    is_called(signs, name) && signs.beside.iter().all(holds)
}

fn is_called(signs: &FolderSigns, name: &OsStr) -> bool {
    signs.names.iter().any(|known| is_spelled(known, name))
}

/// Whether a folder that holds `inside` has a mark of the tool that `signs` are about. A rule
/// without marks asks for none.
pub fn holds_a_mark(signs: &FolderSigns, inside: &[Named]) -> bool {
    signs.marks.is_empty() || signs.marks.iter().any(|mark| is_among(mark, inside))
}

/// Whether what `sign` asks for is in the listing of `parent`.
fn is_beside(sign: &Sign, parent: &Path, beside: &[Named]) -> bool {
    let is_within = sign.within.as_deref().is_none_or(|within| {
        let name = parent.file_name();
        name.is_some_and(|name| name == within)
    });
    is_within && is_among(sign, beside)
}

/// Whether the listing has what `sign` asks for, whatever the folder that was listed is called.
fn is_among(sign: &Sign, listing: &[Named]) -> bool {
    listing.iter().any(|named| is_named_by(sign, named))
}

fn is_file(named: &Named, name: &str) -> bool {
    named.kind == NamedKind::File && named.name == name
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
