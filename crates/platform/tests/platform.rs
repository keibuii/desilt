//! All the reading ports together, on a home in a temporary folder.

#![cfg(target_os = "macos")]

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};

    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, Rule};
    use desilt_core::survey::{Hold, Survey, survey};
    use desilt_platform::MacPlatform;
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
}
