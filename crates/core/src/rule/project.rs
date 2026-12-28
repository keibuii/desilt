//! What a rule for a build folder inside a project is made of.

use super::types::{Evidence, RuleId};

/// One rule for a folder that a tool builds in a project and can make again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRule {
    pub id: RuleId,
    pub folder: FolderSigns,
    /// Programs that must not be working in the project.
    pub running: Vec<String>,
    pub text: ProjectText,
    /// `None` when the folder goes whole or not at all.
    pub parts: Option<PartSigns>,
    /// The ways to make the folder again, at least one.
    pub again: Vec<Recipe>,
}

/// What the user reads about a project rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectText {
    pub name: String,
    pub made_by: String,
    pub recreated_by: String,
    pub cost: String,
}

/// How to tell that a folder is the one a tool made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSigns {
    pub names: Vec<String>,
    /// Of each group, one has to be beside the folder.
    pub beside: Vec<Vec<Sign>>,
    /// One of these has to be directly inside. Empty when what is beside is enough: `beside` and
    /// this are never both empty.
    pub marks: Vec<Sign>,
    /// What the tool makes at the top. `None` when anything may be there.
    pub known: Option<Known>,
}

/// What may be at the top of the folder without being somebody's own file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub entries: Vec<Sign>,
    /// What may be in a folder that people use as well. That folder is known as long as it holds
    /// one of these and nothing else. Each names it in [`Sign::within`].
    pub parts: Vec<Sign>,
    /// A folder that directly holds one of these is known too, whatever its name.
    pub folders_with: Vec<Sign>,
}

/// How to tell which folders directly in the build folder the tool surely made. These can go alone
/// when something foreign is beside them, which then stays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartSigns {
    /// Each part directly holds one of these, whatever its name.
    pub with: Vec<Sign>,
    /// That the tool works again when only its parts were removed.
    pub evidence: Evidence,
}

/// A file or folder that a rule looks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sign {
    /// The name the parent folder has to have.
    pub within: Option<String>,
    /// One level, as in `location.paths`: a name, `name-*` or `name_*`. Never `*` alone.
    pub pattern: String,
    pub kind: SignKind,
}

/// What a [`Sign`] has to be on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignKind {
    File,
    Folder,
}

/// One way to make the folder again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    /// What the user runs to get the folder back, such as `npm ci`.
    pub command: String,
    /// The file beside the folder that says what to install. `None` when the project's own files
    /// do.
    pub file: Option<String>,
    /// What has to be directly inside as well, where one file name serves two tools or a lockfile
    /// may be left over. A plain name. A way without one counts only when nothing else speaks for
    /// another way of the same rule.
    pub mark: Option<Sign>,
    /// The folder that the command makes, one of [`FolderSigns::names`]. For a folder of another
    /// name this way counts as if it were not in the rule. `None` only when there is one name.
    pub folder: Option<String>,
    pub evidence: Evidence,
}
