//! All the reading ports together, on a home in a temporary folder.

#![cfg(target_os = "macos")]

#[cfg(test)]
mod tests {
    use std::env;
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};

    use desilt_core::guard::Refusal;
    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, Rule};
    use desilt_core::survey::{Hold, Survey, survey};
    use desilt_platform::{MacPlatform, RootError};
    use tempfile::TempDir;

    /// What `survey` finds on `home`, with no tool to be found.
    fn surveyed(platform: &MacPlatform, rules: &[Rule]) -> Survey {
        survey(
            rules,
            platform.policy(),
            &platform.read_ports(),
            &mut |_| {},
        )
    }

    fn platform(home: &Path) -> MacPlatform {
        MacPlatform::new(home, OsString::new()).unwrap()
    }

    #[test]
    fn finds_nothing_on_an_empty_home() {
        let home = TempDir::new().unwrap();
        let rules = rule::embedded();

        let found = surveyed(&platform(home.path()), &rules);

        // A rule that asks a tool is listed all the same, to say that the tool is missing.
        for item in &found.items {
            let missing = matches!(item.hold, Some(Hold::ToolMissing(_)));
            assert!(missing && item.targets.is_empty(), "{item:?}");
        }
        assert_eq!(found.unrecognized, Vec::new());
    }

    struct Running(bool);

    impl RunningApps for Running {
        fn any_running(&self, _: &[String]) -> Result<bool, PortError> {
            Ok(self.0)
        }

        fn any_running_from(&self, _: &[PathBuf]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_working_in(&self, _: &[String], _: &Path) -> Result<bool, PortError> {
            Ok(false)
        }
    }

    const RULE: &str = r#"
id = "test-cache"
os = "macos"
tier = "safe"
action = "trash"
location.paths = ["{user_caches}/Test"]

[safety]
running = ["Test.app"]

[text]
name = "Test cache"
recreated_by = "Test"
cost = "Nothing"

[evidence]
source = "https://example.com/"
verified = "Test 1, macOS 27.3, 2026-12-26"
"#;

    /// Every port is given the home as the disk spells it, however it was named.
    #[test]
    fn surveys_a_home_named_through_a_link() {
        let temp = TempDir::new().unwrap();
        let home = temp.path().join("home");
        fs::create_dir_all(home.join("Library/Caches/Test")).unwrap();
        fs::write(home.join("Library/Caches/Test/file"), "content").unwrap();
        symlink(&home, temp.path().join("alias")).unwrap();
        let rules = [rule::parse("test-cache", RULE).unwrap()];
        let platform = platform(&temp.path().join("alias"));
        assert_eq!(platform.policy().home, fs::canonicalize(&home).unwrap());

        let held = |running| {
            let platform =
                self::platform(&temp.path().join("alias")).with_apps(Box::new(Running(running)));
            surveyed(&platform, &rules).items[0].hold.clone()
        };

        assert_eq!(held(true), Some(Hold::AppRunning));
        assert_eq!(held(false), None);
        let found = surveyed(&platform.with_apps(Box::new(Running(false))), &rules);
        assert_eq!(found.items[0].targets.len(), 1);
        assert_eq!(found.items[0].hold, None);
    }

    #[test]
    fn a_home_that_cannot_be_used_is_an_error() {
        let temp = TempDir::new().unwrap();
        let missing = temp.path().join("missing");
        assert!(MacPlatform::new(&missing, OsString::new()).is_err());
        assert!(MacPlatform::new(Path::new("relative"), OsString::new()).is_err());
    }

    /// A home as the disk spells it, with projects in `Code` and in `work/more`.
    fn home_with_projects() -> (TempDir, PathBuf) {
        let temp = TempDir::new().unwrap();
        let home = fs::canonicalize(temp.path()).unwrap().join("home");
        for folder in ["Code/app", "work/more", "Documents"] {
            fs::create_dir_all(home.join(folder)).unwrap();
        }
        (temp, home)
    }

    /// The project roots of the policy when the user typed these paths.
    fn roots(home: &Path, typed: &[PathBuf]) -> Result<Vec<PathBuf>, RootError> {
        let policy = platform(home).policy_with_projects(typed)?;
        Ok(policy.project_roots)
    }

    #[test]
    fn takes_the_project_roots_as_the_disk_spells_them_in_their_order() {
        let (_temp, home) = home_with_projects();
        let (code, more) = (home.join("Code"), home.join("work/more"));
        symlink(&more, home.join("link")).unwrap();
        for (typed, real) in [
            ("Code", &code),
            ("Code/", &code),
            ("Code/.", &code),
            ("Code/app/..", &code),
            ("code", &code),
            ("link", &more),
            ("link/", &more),
        ] {
            let found = roots(&home, &[home.join(typed)]);
            assert_eq!(found, Ok(vec![real.clone()]), "{typed}");
        }
        let both = roots(&home, &[more.clone(), code.clone()]);
        assert_eq!(both, Ok(vec![more, code]));
        assert_eq!(roots(&home, &[]), Ok(Vec::new()));
    }

    // The folder that all tests of this file run in is only read.
    #[test]
    fn takes_a_relative_project_root_from_the_current_folder() {
        let current = fs::canonicalize(env::current_dir().unwrap()).unwrap();
        let around = current.parent().unwrap();
        for (typed, real) in [(".", &*current), ("src", &current.join("src"))] {
            let found = roots(around, &[PathBuf::from(typed)]);
            assert_eq!(found, Ok(vec![real.to_owned()]), "{typed}");
        }
    }

    #[test]
    fn keeps_everything_else_of_the_policy_beside_the_project_roots() {
        let (_temp, home) = home_with_projects();
        let platform = platform(&home);

        let mut policy = platform.policy_with_projects(&[home.join("Code")]).unwrap();
        assert!(platform.policy().project_roots.is_empty());
        policy.project_roots.clear();

        assert_eq!(format!("{policy:?}"), format!("{:?}", platform.policy()));
    }

    #[test]
    fn refuses_a_project_root_that_the_guard_keeps_out() {
        let (temp, home) = home_with_projects();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(home.join("Documents"), home.join("papers")).unwrap();
        symlink(&outside, home.join("away")).unwrap();
        for (typed, refusal) in [
            (home.join("Documents"), Refusal::Protected),
            (home.join("papers"), Refusal::Protected),
            (home.clone(), Refusal::OutsideHome),
            (home.join("Code/../.."), Refusal::OutsideHome),
            (home.join("away"), Refusal::OutsideHome),
            (outside, Refusal::OutsideHome),
        ] {
            // One that is fine before it changes nothing.
            let found = roots(&home, &[home.join("Code"), typed.clone()]);
            assert_eq!(found, Err(RootError::Refused(typed, refusal)));
        }
    }

    #[test]
    fn says_which_project_root_is_missing_or_no_folder() {
        let (_temp, home) = home_with_projects();
        fs::write(home.join("file"), "").unwrap();
        symlink(home.join("file"), home.join("to-file")).unwrap();
        symlink(home.join("gone"), home.join("dangling")).unwrap();

        for name in ["missing", "dangling"] {
            let typed = home.join(name);
            let expected = RootError::Unreadable(typed.clone(), PortError::NotFound);
            assert_eq!(roots(&home, &[typed]), Err(expected));
        }
        for name in ["file", "to-file"] {
            let typed = home.join(name);
            let found = roots(&home, std::slice::from_ref(&typed));
            let Err(RootError::Unreadable(path, PortError::Other(reason))) = found else {
                panic!("{found:?}");
            };
            assert_eq!(path, typed);
            assert!(reason.contains("not a folder"), "{reason}");
        }
    }
}
