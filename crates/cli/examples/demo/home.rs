//! The made-up home and what is written into it. Nothing is written through a link.

use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use desilt::App;
use desilt_core::ports::PortError;
use desilt_platform::MacPlatform;

use crate::caches::{
    CACHES, OWN_FILES, OWN_TEXT, OnlyFirefox, TOOLS, Tool, VERSION, cache_state, is_kept,
    own_file_state, quoted,
};
use crate::program::unlocked;
use crate::projects::tried;

/// What the note says once everything is in place.
const FILLED: &str = "filled, repositories written by hand\n";

/// The made-up home, the folder with the made-up tools, and the note that both are complete.
pub(crate) struct Demo {
    pub(crate) home: PathBuf,
    pub(crate) bin: PathBuf,
    pub(crate) note: PathBuf,
}

impl Demo {
    /// In `target/demo` of the project, which is made when it is missing.
    pub(crate) fn new(project: &Path) -> io::Result<Demo> {
        let root = make_folders(&fs::canonicalize(project)?, Path::new("target/demo"))?;
        Ok(Demo {
            home: make_folders(&root, Path::new("home"))?,
            bin: make_folders(&root, Path::new("bin"))?,
            note: root.join("filled"),
        })
    }

    /// Whether [`Demo::fill`] once came to its end. A file that is lost later does not count,
    /// or it would come back before anyone could see that.
    pub(crate) fn is_filled(&self) -> bool {
        fs::read_to_string(&self.note).is_ok_and(|text| text == FILLED)
    }

    /// Writes every made-up file and tool, also over an old one. Removes nothing.
    pub(crate) fn fill(&self) -> io::Result<()> {
        // Emptied first, so that it says nothing while this is unfinished.
        make_file(&self.note)?;
        for (path, size) in CACHES {
            // Real bytes, as an empty file of that length would take no room.
            self.made(path)?.write_all(&vec![1; *size])?;
        }
        for path in OWN_FILES {
            self.made(path)?.write_all(OWN_TEXT.as_bytes())?;
        }
        TOOLS.iter().try_for_each(|tool| self.make_tool(tool))?;
        self.fill_projects()?;
        make_file(&self.note)?.write_all(FILLED.as_bytes())
    }

    pub(crate) fn made(&self, below_home: &str) -> io::Result<File> {
        let below_home = Path::new(below_home);
        let folder = below_home.parent().unwrap_or(Path::new(""));
        make_folders(&self.home, folder)?;
        make_file(&self.home.join(below_home))
    }

    /// A script that names each file it removes by its whole path. It uses no variable, so
    /// it does the same to nothing else, whoever runs it and from wherever.
    pub(crate) fn make_tool(&self, tool: &Tool) -> io::Result<()> {
        let mut script = format!("#!/bin/sh\ncase \"$*\" in\n--version) echo {VERSION} ;;\n");
        for (question, folder) in tool.answers {
            let folder = quoted(&self.home.join(folder));
            script += &format!("'{question}') echo {folder} ;;\n");
        }
        for (command, files) in tool.removes {
            let files = files.iter().map(|file| quoted(&self.home.join(file)));
            let files = files.collect::<Vec<_>>().join(" ");
            script += &format!("'{command}') /bin/rm -f {files} ;;\n");
        }
        script += "*) exit 1 ;;\nesac\n";
        let path = self.bin.join(tool.name);
        make_file(&path)?.write_all(script.as_bytes())?;
        fs::set_permissions(&path, Permissions::from_mode(0o755))
    }

    /// Prints what is left, and whether every file that has to stay is as it was.
    pub(crate) fn check(&self, out: &mut dyn Write) -> io::Result<bool> {
        writeln!(out, "~ is the made-up home {}\n", self.home.display())?;
        writeln!(out, "Caches:")?;
        for (path, _) in CACHES {
            let state = cache_state(&self.home.join(path));
            writeln!(out, "  {state:<7}  ~/{path}")?;
        }
        writeln!(out, "\nYour own files, which nothing may remove:")?;
        for path in OWN_FILES {
            let state = own_file_state(&self.home.join(path));
            writeln!(out, "  {state:<7}  ~/{path}")?;
        }
        let mut own_files = OWN_FILES.iter();
        let all_own = own_files.all(|path| is_kept(&self.home.join(path)));
        Ok(self.check_projects(out)? && all_own)
    }

    /// The real program, with the made-up home and tools and no rule locked.
    pub(crate) fn app(&self) -> Result<App, PortError> {
        let platform = MacPlatform::new(&self.home, self.bin.clone().into_os_string())?;
        Ok(App {
            rules: unlocked(),
            project_rules: tried(),
            platform: platform.with_apps(Box::new(OnlyFirefox)),
        })
    }
}

/// The folder `below` inside `base`, each part of it made when it is missing. Fails at a link
/// before anything is made behind it, as that could be anywhere.
pub(crate) fn make_folders(base: &Path, below: &Path) -> io::Result<PathBuf> {
    let mut folder = base.to_owned();
    for part in below {
        folder.push(part);
        match fs::symlink_metadata(&folder) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err(not_made_here(&folder)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&folder)?,
            Err(error) => return Err(error),
        }
    }
    Ok(folder)
}

/// An empty file, also in place of an old one. Fails at a link of either kind: what is
/// written there would change a file somewhere else.
pub(crate) fn make_file(path: &Path) -> io::Result<File> {
    match fs::symlink_metadata(path) {
        Ok(found) if !found.is_file() || found.nlink() > 1 => Err(not_made_here(path)),
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        Ok(_) | Err(_) => File::create(path),
    }
}

pub(crate) fn not_made_here(path: &Path) -> io::Error {
    let path = path.display();
    io::Error::other(format!("{path} was not made by the demo, so it stops here"))
}
