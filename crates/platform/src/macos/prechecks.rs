//! Runs the checks that rules name.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use desilt_core::ports::{PortError, Prechecks};
use desilt_core::rule::Precheck;

use super::port_error;

/// The link mode under which what uv installs keeps pointing into its cache, so that neither
/// `uv cache clean` nor `uv cache prune` is safe.
const SYMLINK: &str = "symlink";

/// The checks, against what was read from the environment.
///
/// A setting inside a single project cannot be seen: its `uv.toml` or `pyproject.toml`, or a
/// `--link-mode` given to one command. Nor can a variable set only where uv is run.
pub struct MacPrechecks {
    /// The value of `UV_LINK_MODE`.
    pub env_link_mode: Option<String>,
    /// Every file that can set the link mode for more than one project.
    pub config_files: Vec<PathBuf>,
    /// The Go build cache.
    pub go_cache: PathBuf,
}

impl Prechecks for MacPrechecks {
    fn passes(&self, precheck: Precheck) -> Result<bool, PortError> {
        match precheck {
            Precheck::UvLinkModeNotSymlink => self.uv_links_are_safe(),
            Precheck::NoGoFuzzInputs => holds_no_fuzz_inputs(&self.go_cache),
        }
    }
}

impl MacPrechecks {
    /// All of them count, whichever uv would prefer: any use of uv may rely on links.
    fn uv_links_are_safe(&self) -> Result<bool, PortError> {
        let set = self.env_link_mode.as_deref();
        if set.is_some_and(|mode| mode.eq_ignore_ascii_case(SYMLINK)) {
            return Ok(false);
        }
        for file in &self.config_files {
            if asks_for_symlinks(file)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Whether the Go build cache holds no fuzzing inputs: its `fuzz` folder is missing or empty.
/// A link or a file of that name counts as holding some, as what it stands for is not known.
fn holds_no_fuzz_inputs(go_cache: &Path) -> Result<bool, PortError> {
    let fuzz = go_cache.join("fuzz");
    let kind = match fs::symlink_metadata(&fuzz) {
        Ok(metadata) => metadata.file_type(),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(port_error(error)),
    };
    if !kind.is_dir() {
        return Ok(false);
    }
    // One entry is enough, so no more is read.
    let first = fs::read_dir(&fuzz).map_err(port_error)?.next();
    let first = first.transpose().map_err(port_error)?;
    Ok(first.is_none())
}

/// The Go build cache, given `home` and the value of `GOCACHE`. An empty value counts as not
/// set. A cache named in Go's own settings file is not looked for, because tools are run with
/// `GOENV=off`. Nor is one named in `$GOROOT/go.env`: the "at least" figure may then be higher
/// than what is freed, as `-cache` never removes `fuzz`.
pub(crate) fn go_cache(home: &Path, gocache: Option<&OsStr>) -> PathBuf {
    match non_empty(gocache) {
        Some(folder) => home.join(folder),
        None => home.join("Library/Caches/go-build"),
    }
}

/// Whether `file` sets `link-mode` to `symlink`, for uv or for `uv pip`. Both places are looked
/// at in every file: the top level, as `uv.toml` has it, and `[tool.uv]`, as `pyproject.toml`
/// does.
fn asks_for_symlinks(file: &Path) -> Result<bool, PortError> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        // Nothing is there, also when a part of the path is a file.
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(false);
        }
        Err(error) => return Err(port_error(error)),
    };
    let config: toml::Table = toml::from_str(&text)
        .map_err(|_| PortError::Other(format!("`{}` is not valid TOML", file.display())))?;
    let tool = config.get("tool").and_then(|tool| tool.get("uv"));
    let in_tool = tool.and_then(toml::Value::as_table);
    Ok([Some(&config), in_tool]
        .into_iter()
        .flatten()
        .any(sets_symlinks))
}

/// Whether this table of settings, or its `pip` table, says `symlink`.
fn sets_symlinks(settings: &toml::Table) -> bool {
    let pip = settings.get("pip").and_then(|pip| pip.get("link-mode"));
    [settings.get("link-mode"), pip]
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
        .any(|mode| mode.eq_ignore_ascii_case(SYMLINK))
}

/// The files of uv that apply to more than one project, given `home` and the values of
/// `XDG_CONFIG_HOME`, `XDG_CONFIG_DIRS` and `UV_CONFIG_FILE`. An empty value counts as not
/// set. `~/uv.toml` and `~/pyproject.toml` are two, as uv finds them from projects below home.
///
/// Source: <https://docs.astral.sh/uv/concepts/configuration-files/>
pub(crate) fn uv_config_files(
    home: &Path,
    xdg_config_home: Option<&OsStr>,
    xdg_config_dirs: Option<&OsStr>,
    uv_config_file: Option<&OsStr>,
) -> Vec<PathBuf> {
    let dirs = non_empty(xdg_config_dirs).unwrap_or(OsStr::new("/etc/xdg"));
    // uv ignores a relative XDG_CONFIG_HOME, as the XDG specification says, but not a relative
    // folder of XDG_CONFIG_DIRS. It is run from home, so that is where a relative name leads.
    let config_home = non_empty(xdg_config_home)
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute());
    let config_dirs = std::env::split_paths(dirs)
        .filter(|folder| !folder.as_os_str().is_empty())
        .map(|folder| home.join(folder));
    let mut files = vec![
        home.join(".config/uv/uv.toml"),
        home.join("uv.toml"),
        home.join("pyproject.toml"),
        PathBuf::from("/etc/uv/uv.toml"),
    ];
    let folders = config_home.into_iter().chain(config_dirs);
    files.extend(folders.map(|folder| folder.join("uv/uv.toml")));
    files.extend(non_empty(uv_config_file).map(|file| home.join(file)));
    files
}

fn non_empty(value: Option<&OsStr>) -> Option<&OsStr> {
    value.filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};

    use tempfile::TempDir;

    use super::*;

    const CHECK: Precheck = Precheck::UvLinkModeNotSymlink;
    const SYMLINK: &str = "link-mode = \"symlink\"\n";

    fn passes(env: Option<&str>, files: &[PathBuf]) -> Result<bool, PortError> {
        let checks = MacPrechecks {
            env_link_mode: env.map(str::to_owned),
            config_files: files.to_vec(),
            go_cache: PathBuf::new(),
        };
        checks.passes(CHECK)
    }

    fn write(file: &Path, text: &str) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    /// The answer for a home whose `~/.config/uv/uv.toml` holds `text`.
    fn with_config(text: &str) -> Result<bool, PortError> {
        let home = TempDir::new().unwrap();
        let file = home.path().join(".config/uv/uv.toml");
        write(&file, text);
        passes(None, &[file])
    }

    #[test]
    fn uv_symlink_mode_fails_the_precheck() {
        let home = TempDir::new().unwrap();
        let files = uv_config_files(home.path(), None, None, None);
        let own: Vec<PathBuf> = files
            .into_iter()
            .filter(|file| file.starts_with(home.path()))
            .collect();
        assert_eq!(passes(None, &own), Ok(true));
        assert_eq!(passes(Some("symlink"), &own), Ok(false));
        write(&home.path().join(".config/uv/uv.toml"), SYMLINK);
        assert_eq!(passes(None, &own), Ok(false));
    }

    #[test]
    fn other_link_modes_pass() {
        assert_eq!(passes(Some("copy"), &[]), Ok(true));
        assert_eq!(passes(Some(""), &[]), Ok(true));
        assert_eq!(with_config("link-mode = \"hardlink\"\n"), Ok(true));
        assert_eq!(with_config("[pip]\nlink-mode = \"clone\"\n"), Ok(true));
        assert_eq!(with_config(""), Ok(true));
    }

    #[test]
    fn reads_the_link_mode_of_the_pip_table() {
        assert_eq!(with_config("[pip]\nlink-mode = \"symlink\"\n"), Ok(false));
        let both = "link-mode = \"copy\"\n[pip]\nlink-mode = \"symlink\"\n";
        assert_eq!(with_config(both), Ok(false));
    }

    /// The answer for a home whose `~/pyproject.toml` holds `text`.
    fn with_pyproject(text: &str) -> Result<bool, PortError> {
        let home = TempDir::new().unwrap();
        write(&home.path().join("pyproject.toml"), text);
        let files = uv_config_files(home.path(), None, None, None);
        let own = files
            .into_iter()
            .filter(|file| file.starts_with(home.path()));
        passes(None, &own.collect::<Vec<_>>())
    }

    #[test]
    fn reads_the_uv_table_of_a_pyproject() {
        let top = "[tool.uv]\nlink-mode = \"symlink\"\n";
        assert_eq!(with_pyproject(top), Ok(false));
        let pip = "[tool.uv.pip]\nlink-mode = \"symlink\"\n";
        assert_eq!(with_pyproject(pip), Ok(false));
        assert_eq!(with_config(top), Ok(false));
        let none = "[project]\nname = \"x\"\n[tool.other]\nlink-mode = \"symlink\"\n";
        assert_eq!(with_pyproject(none), Ok(true));
        assert_eq!(
            with_pyproject("[tool.uv]\nlink-mode = \"copy\"\n"),
            Ok(true)
        );
    }

    #[test]
    fn a_config_that_cannot_be_read_is_an_error() {
        assert!(matches!(
            with_config("link-mode = "),
            Err(PortError::Other(_))
        ));
        let home = TempDir::new().unwrap();
        let file = home.path().join("uv.toml");
        write(&file, "");
        fs::set_permissions(&file, Permissions::from_mode(0o000)).unwrap();
        assert_eq!(passes(None, &[file]), Err(PortError::Denied));
        let folder = home.path().to_path_buf();
        assert!(passes(None, &[folder]).is_err());
    }

    #[test]
    fn a_missing_file_says_nothing() {
        let home = TempDir::new().unwrap();
        write(&home.path().join("plain"), "");
        let missing = [
            home.path().join("uv.toml"),
            home.path().join("plain/uv.toml"),
        ];
        assert_eq!(passes(None, &missing), Ok(true));
    }

    fn listed(values: [Option<&str>; 3]) -> Vec<PathBuf> {
        let [home_variable, dirs, file] = values.map(|value| value.map(OsStr::new));
        uv_config_files(Path::new("/h"), home_variable, dirs, file)
    }

    #[test]
    fn lists_every_config_file_of_uv() {
        let expected = [
            "/h/.config/uv/uv.toml",
            "/h/uv.toml",
            "/h/pyproject.toml",
            "/etc/uv/uv.toml",
            "/etc/xdg/uv/uv.toml",
        ];
        assert_eq!(listed([None; 3]), expected.map(PathBuf::from));
        assert_eq!(listed([Some(""); 3]), expected.map(PathBuf::from));
        let all = listed([Some("/x"), Some("/a:/b"), Some("/u.toml")]);
        let more = ["/x/uv/uv.toml", "/a/uv/uv.toml", "/b/uv/uv.toml", "/u.toml"];
        for file in expected[..4].iter().chain(&more) {
            assert!(all.contains(&PathBuf::from(file)), "{file}: {all:?}");
        }
        assert!(!all.contains(&PathBuf::from("/etc/xdg/uv/uv.toml")));
    }

    // uv is asked from home, so that is where a relative name leads.
    #[test]
    fn takes_a_relative_config_file_from_home() {
        assert!(listed([None, None, Some("u.toml")]).contains(&PathBuf::from("/h/u.toml")));
        // uv uses a relative folder of XDG_CONFIG_DIRS, but not a relative XDG_CONFIG_HOME.
        let relative = listed([Some("x"), Some("a:"), None]);
        assert!(relative.contains(&PathBuf::from("/h/a/uv/uv.toml")));
        assert!(!relative.contains(&PathBuf::from("/h/x/uv/uv.toml")));
        assert!(
            relative.iter().all(|file| file.is_absolute()),
            "{relative:?}"
        );
    }

    /// The answer of the fuzz check for the Go build cache at `folder`.
    fn fuzz_free(folder: &Path) -> Result<bool, PortError> {
        let checks = MacPrechecks {
            env_link_mode: None,
            config_files: Vec::new(),
            go_cache: folder.to_path_buf(),
        };
        checks.passes(Precheck::NoGoFuzzInputs)
    }

    #[test]
    fn a_go_cache_without_fuzzing_inputs_passes() {
        let temp = TempDir::new().unwrap();
        let cache = temp.path().join("go-build");
        assert_eq!(fuzz_free(&cache), Ok(true));
        write(&cache.join("00/x"), "");
        assert_eq!(fuzz_free(&cache), Ok(true));
        fs::create_dir(cache.join("fuzz")).unwrap();
        assert_eq!(fuzz_free(&cache), Ok(true));
    }

    #[test]
    fn anything_in_fuzz_fails_the_precheck() {
        let temp = TempDir::new().unwrap();
        let file = temp.path().join("file");
        write(&file.join("fuzz/x"), "");
        assert_eq!(fuzz_free(&file), Ok(false));
        let folder = temp.path().join("folder");
        fs::create_dir_all(folder.join("fuzz/example.com")).unwrap();
        assert_eq!(fuzz_free(&folder), Ok(false));
    }

    #[test]
    fn a_fuzz_that_is_not_a_folder_fails_the_precheck() {
        let temp = TempDir::new().unwrap();
        let file = temp.path().join("file");
        write(&file.join("fuzz"), "");
        assert_eq!(fuzz_free(&file), Ok(false));
        let linked = temp.path().join("linked");
        fs::create_dir_all(linked.join("empty")).unwrap();
        symlink(linked.join("empty"), linked.join("fuzz")).unwrap();
        assert_eq!(fuzz_free(&linked), Ok(false));
    }

    #[test]
    fn a_go_cache_that_cannot_be_read_is_an_error() {
        let temp = TempDir::new().unwrap();
        let fuzz = temp.path().join("go-build/fuzz");
        fs::create_dir_all(&fuzz).unwrap();
        fs::set_permissions(&fuzz, Permissions::from_mode(0o000)).unwrap();
        assert_eq!(
            fuzz_free(&temp.path().join("go-build")),
            Err(PortError::Denied)
        );
        fs::set_permissions(&fuzz, Permissions::from_mode(0o700)).unwrap();
        write(&temp.path().join("plain"), "");
        assert!(fuzz_free(&temp.path().join("plain")).is_err());
    }

    #[test]
    fn looks_for_the_go_cache_where_gocache_says() {
        let home = Path::new("/h");
        let found = |value: Option<&str>| go_cache(home, value.map(OsStr::new));
        assert_eq!(found(None), Path::new("/h/Library/Caches/go-build"));
        assert_eq!(found(Some("")), Path::new("/h/Library/Caches/go-build"));
        assert_eq!(found(Some("/x/build")), Path::new("/x/build"));
        assert_eq!(found(Some("build")), Path::new("/h/build"));
    }
}
