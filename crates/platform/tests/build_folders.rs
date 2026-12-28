//! Removing whole build folders, on homes in temporary folders and with every real port. Nothing
//! here moves anything to a Trash, except on a disk image of the test's own.

#![cfg(target_os = "macos")]

#[cfg(test)]
#[expect(dead_code, reason = "this file needs only the image of the helpers")]
mod support;

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ffi::{OsStr, OsString};
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};

    use desilt_core::clean::{Outcome, Status, execute};
    use desilt_core::guard::{ClearedFolder, ClearedPath};
    use desilt_core::plan::{Removal, build_for_projects};
    use desilt_core::ports::{PortError, Remover, RunningApps, WritePorts};
    use desilt_core::projects::{BuildFolder, survey};
    use desilt_core::rule::parse_project;
    use desilt_platform::MacPlatform;
    use desilt_platform::remover::FsRemover;
    use serde_json::Value;
    use tempfile::TempDir;

    use super::support::ApfsImage;

    const RULE: &str = r#"
id = "tool"

[folder]
names = ["build"]
beside = [["tool.toml"]]
marks = [".tool"]
known = [".tool", "out/"]

[safety]
running = ["tool"]

[text]
name = "A build folder"
made_by = "A tool"
recreated_by = "It is built again"
cost = "The next build takes longer"

[[again]]
command = "tool build"
source = "https://example.com/"
verified = "Tool 1, macOS 27.3, 2026-12-27"
"#;

    /// The same, of which each folder with a `.lock` can go alone.
    fn rule_with_parts() -> String {
        let parts = r#"
[parts]
with = [".lock"]
source = "https://example.com/"
verified = "Tool 1, macOS 27.3, 2026-12-27"
"#;
        format!("{RULE}{parts}")
    }

    /// The files of a project. Each holds its own name here.
    const PROJECT: [&str; 4] = ["tool.toml", "source", "build/.tool", "build/out/built"];

    struct NothingRuns;

    impl RunningApps for NothingRuns {
        fn any_running(&self, _: &[String]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_running_from(&self, _: &[PathBuf]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_working_in(&self, _: &[String], _: &Path) -> Result<bool, PortError> {
            Ok(false)
        }
    }

    /// Does something once the folder is cleared, and then lets the real remover go on.
    struct Meanwhile<F: Fn()>(F);

    impl<F: Fn()> Remover for Meanwhile<F> {
        fn trash_contents(&self, _: ClearedPath) -> Result<(), PortError> {
            panic!("a build folder was taken for a cache");
        }

        fn delete_contents(&self, _: ClearedPath) -> Result<(), PortError> {
            panic!("a build folder was taken for a cache");
        }

        fn trash_folder(&self, target: ClearedFolder) -> Result<Option<PathBuf>, PortError> {
            (self.0)();
            FsRemover.trash_folder(target)
        }

        fn delete_folder(&self, target: ClearedFolder) -> Result<(), PortError> {
            (self.0)();
            FsRemover.delete_folder(target)
        }
    }

    /// A home with two projects in `code`, each with a build folder.
    struct Home(PathBuf);

    impl Home {
        /// `root` is a temporary folder or a volume of the test's own.
        fn new(root: &Path) -> Home {
            let home = Home(fs::canonicalize(root).unwrap().join("home"));
            for name in PROJECT {
                home.file(&format!("code/app/{name}"), name);
                home.file(&format!("code/other/{name}"), name);
            }
            home
        }

        /// Writes a file below home, with the folders it needs.
        fn file(&self, path: &str, content: &str) -> PathBuf {
            let file = self.0.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, content).unwrap();
            file
        }

        fn project(&self) -> PathBuf {
            self.0.join("code/app")
        }

        /// The folder that the tests choose.
        fn build(&self) -> PathBuf {
            self.project().join("build")
        }

        /// A link in the build folder, which may only point inside this home.
        fn link(&self, target: &Path, name: &str) {
            assert!(target.starts_with(&self.0));
            symlink(target, self.build().join(name)).unwrap();
        }

        /// Moves the build folder away, and returns where it went.
        #[expect(clippy::disallowed_methods, reason = "moves the test's own folder")]
        fn move_away(&self) -> PathBuf {
            let aside = self.0.join("aside");
            fs::rename(self.build(), &aside).unwrap();
            aside
        }

        /// Looks for build folders, chooses the one of `app` and removes it. `meanwhile` is
        /// called after the last check of the core.
        fn remove(&self, removal: Removal, meanwhile: impl Fn()) -> Status {
            self.remove_with(removal, &Meanwhile(meanwhile)).status
        }

        fn remove_with(&self, removal: Removal, remover: &dyn Remover) -> Outcome {
            let mut outcomes = self.outcomes(RULE, removal, remover);
            assert_eq!(outcomes.len(), 1);
            outcomes.remove(0)
        }

        /// One for each step of the plan for the build folder of `app`.
        fn outcomes(&self, rule: &str, removal: Removal, remover: &dyn Remover) -> Vec<Outcome> {
            let platform = MacPlatform::new(&self.0, OsString::new()).unwrap();
            let platform = platform.with_apps(Box::new(NothingRuns));
            let named = [self.0.join("code")];
            let policy = platform.policy_with_projects(&named).unwrap();
            let rules = [parse_project("tool", rule).unwrap()];
            let read = platform.read_ports();
            let found = survey(&rules, &policy, &read).unwrap();
            assert_eq!(found.folders.len(), 2, "{:?}", found.folders);
            let is_chosen = |folder: &&BuildFolder| folder.path == self.build();
            let chosen: Vec<&BuildFolder> = found.folders.iter().filter(is_chosen).collect();
            let plan = build_for_projects(&chosen, removal);
            assert!(!plan.steps().is_empty(), "{chosen:?}");
            let roots = &policy.project_roots;
            let writers = platform.open_project_writers(roots).unwrap();
            let write = WritePorts {
                remover,
                ..writers.ports()
            };
            execute(plan, writers.policy(), &read, &write)
        }

        fn delete(&self) -> Status {
            self.remove(Removal::Permanent, || {})
        }

        /// Everything outside of the chosen folder is as it was made.
        fn assert_the_rest_stays(&self) {
            assert_eq!(names_in(&self.project()), ["source", "tool.toml"]);
            let other = self.0.join("code/other");
            for name in PROJECT {
                assert_is_file(&other.join(name), name);
            }
            for name in ["tool.toml", "source"] {
                assert_is_file(&self.project().join(name), name);
            }
        }
    }

    fn home() -> (TempDir, Home) {
        let temp = tempfile::tempdir().unwrap();
        let home = Home::new(temp.path());
        (temp, home)
    }

    fn names_in(folder: &Path) -> Vec<OsString> {
        let entries = fs::read_dir(folder).unwrap();
        let mut names: Vec<OsString> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    }

    fn assert_is_file(path: &Path, content: &str) {
        assert_eq!(fs::read_to_string(path).unwrap(), content, "{path:?}");
    }

    /// The build folder that [`Home::new`] made is all there, wherever it is now.
    fn assert_whole(build: &Path) {
        assert_is_file(&build.join(".tool"), "build/.tool");
        assert_is_file(&build.join("out/built"), "build/out/built");
    }

    fn message(status: Status) -> String {
        match status {
            Status::Failed(PortError::Other(message)) => message,
            other => panic!("{other:?}"),
        }
    }

    fn assert_nothing_was_removed(status: Status) {
        let message = message(status);
        assert!(message.starts_with("nothing was removed"), "{message}");
        assert!(!message.contains("may already be"), "{message}");
    }

    #[test]
    fn delete_removes_the_whole_folder_and_nothing_beside_it() {
        let (_temp, home) = home();
        home.file("code/app/build/out/deep/.hidden", "built");

        assert_eq!(home.delete(), Status::Done);

        home.assert_the_rest_stays();
    }

    #[test]
    fn delete_removes_only_the_parts_beside_something_foreign() {
        let (_temp, home) = home();
        let parts = ["debug/.lock", "debug/deps/app", "release/.lock"];
        // The last is called like a part, and nothing in it shows that the tool made it.
        let stays = ["samples/one.txt", "samples/.git/HEAD", "notes", "fast/app"];
        for name in parts.iter().chain(&stays) {
            home.file(&format!("code/app/build/{name}"), name);
        }
        home.link(&home.build().join("debug"), "latest");
        let remover = Meanwhile(|| {});

        let outcomes = home.outcomes(&rule_with_parts(), Removal::Permanent, &remover);

        let removed: Vec<_> = outcomes.iter().map(|one| one.target.as_path()).collect();
        assert_eq!(
            removed,
            ["debug", "release"].map(|name| home.build().join(name))
        );
        assert!(outcomes.iter().all(|one| one.status == Status::Done));
        let left = [".tool", "fast", "latest", "notes", "out", "samples"];
        assert_eq!(names_in(&home.build()), left);
        assert_whole(&home.build());
        for name in stays {
            assert_is_file(&home.build().join(name), name);
        }
    }

    #[test]
    fn delete_removes_the_links_in_a_folder_but_not_what_they_lead_to() {
        let (_temp, home) = home();
        let outside = home.file("outside/data", "outside");
        for (target, name) in [
            (outside.parent().unwrap(), "out/to-folder"),
            (&*outside, "out/to-file"),
            (&*home.project(), "out/up"),
            (&*home.0.join("gone"), "out/dangling"),
        ] {
            home.link(target, name);
        }

        assert_eq!(home.delete(), Status::Done);

        home.assert_the_rest_stays();
        assert_is_file(&outside, "outside");
    }

    #[test]
    fn delete_refuses_another_folder_put_in_its_place() {
        let (_temp, home) = home();
        let replace = || {
            home.move_away();
            home.file("code/app/build/new", "new");
        };

        assert_nothing_was_removed(home.remove(Removal::Permanent, replace));

        assert_is_file(&home.build().join("new"), "new");
        assert_whole(&home.0.join("aside"));
    }

    #[test]
    fn delete_refuses_a_link_put_in_its_place() {
        let (_temp, home) = home();
        // To the very folder that was cleared, and to another one.
        for target in ["aside", "code/other/build"] {
            let target = home.0.join(target);
            let link = || {
                home.move_away();
                symlink(&target, home.build()).unwrap();
            };

            assert_nothing_was_removed(home.remove(Removal::Permanent, link));

            assert!(fs::symlink_metadata(home.build()).unwrap().is_symlink());
            assert_whole(&home.0.join("aside"));
            assert_whole(&home.0.join("code/other/build"));
            put_back(&home);
        }
    }

    #[expect(clippy::disallowed_methods, reason = "moves the test's own folder")]
    fn put_back(home: &Home) {
        fs::remove_file(home.build()).unwrap();
        fs::rename(home.0.join("aside"), home.build()).unwrap();
    }

    // Nothing was removed here, so it may not count as done.
    #[test]
    fn delete_does_not_take_a_folder_that_was_moved_away_for_removed() {
        let (_temp, home) = home();
        let move_away = || {
            home.move_away();
        };

        assert_nothing_was_removed(home.remove(Removal::Permanent, move_away));

        assert_whole(&home.0.join("aside"));
    }

    fn permit(folder: &Path, mode: u32) {
        fs::set_permissions(folder, Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn delete_says_that_part_may_be_gone_when_it_stops_midway() {
        let (_temp, home) = home();
        let kept = home.file("code/app/build/out/locked/kept", "kept");
        let locked = kept.parent().unwrap();
        permit(locked, 0o500);

        let status = home.delete();

        // Given back first, so that the temporary folder can be removed.
        permit(locked, 0o700);
        let message = message(status);
        let part = "part or all of it may already be gone";
        assert!(message.contains(part), "{message}");
        assert!(message.contains("Permission denied"), "{message}");
        assert!(!message.contains("nothing was removed"), "{message}");
        assert_is_file(&kept, "kept");
    }

    // The folder that was cleared is out of reach and another one is in its place, so nothing
    // could get into the user's Trash even if this lock were broken.
    #[cfg(debug_assertions)]
    #[test]
    fn debug_builds_move_no_folder_to_the_trash_of_the_users_volume() {
        let (_temp, home) = home();
        let replace = || {
            home.move_away();
            fs::create_dir(home.build()).unwrap();
        };

        let message = message(home.remove(Removal::Trash, replace));

        assert!(message.contains("a debug build"), "{message}");
        assert!(home.build().is_dir());
        assert_whole(&home.0.join("aside"));
    }

    /// Stands in for the Trash: what goes there is moved to this place, which is told or not.
    struct MadeUpTrash {
        place: PathBuf,
        is_told: bool,
    }

    impl Remover for MadeUpTrash {
        fn trash_contents(&self, _: ClearedPath) -> Result<(), PortError> {
            panic!("a build folder was taken for a cache");
        }

        fn delete_contents(&self, _: ClearedPath) -> Result<(), PortError> {
            panic!("a build folder was taken for a cache");
        }

        #[expect(clippy::disallowed_methods, reason = "moves the test's own folder")]
        fn trash_folder(&self, target: ClearedFolder) -> Result<Option<PathBuf>, PortError> {
            fs::rename(target.as_path(), &self.place).unwrap();
            Ok(self.is_told.then(|| self.place.clone()))
        }

        fn delete_folder(&self, _: ClearedFolder) -> Result<(), PortError> {
            panic!("a folder for the Trash was deleted");
        }
    }

    #[test]
    fn the_log_says_where_in_the_trash_a_folder_lies() {
        for is_told in [true, false] {
            let (_temp, home) = home();
            let place = home.0.join("build 18.22.31");
            let trash = MadeUpTrash { place, is_told };

            let outcome = home.remove_with(Removal::Trash, &trash);

            assert_eq!(outcome.status, Status::Done);
            assert_whole(&trash.place);
            let log = home.0.join("Library/Logs/desilt/operations.jsonl");
            let log = fs::read_to_string(log).unwrap();
            let last: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
            assert_eq!(last["status"], "done");
            assert_eq!(last["path"], home.build().to_str().unwrap());
            let place = is_told.then(|| trash.place.to_str().unwrap());
            assert_eq!(last.get("moved_to").and_then(Value::as_str), place);
        }
    }

    // It is mounted after the last check of the core, which would see it.
    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn delete_leaves_a_folder_that_holds_a_mounted_volume() {
        let temp = tempfile::tempdir().unwrap();
        let home = Home::new(temp.path());
        // Spelled from `temp.path()`, which the image checks it against.
        let mount = temp.path().join("home/code/app/build/out/mounted");
        fs::create_dir(&mount).unwrap();
        let (temp, image) = (RefCell::new(Some(temp)), RefCell::new(None));
        let mount_it = || {
            let temp = temp.take().unwrap();
            let mounted = ApfsImage::mounted_in("dc-build-mount", temp, &mount);
            fs::write(mounted.path().join("on-volume"), "stays").unwrap();
            image.replace(Some(mounted));
        };

        let status = home.remove(Removal::Permanent, mount_it);

        let image = image.take().unwrap();
        assert_nothing_was_removed(status);
        assert_is_file(&image.path().join("on-volume"), "stays");
        assert_whole(&home.build());
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn trash_takes_the_folder_as_one_item() {
        let image = ApfsImage::new("dc-build-trash");
        let home = Home::new(image.path());
        // Whatever the program's own lock does, this test never trashes on the volume of a home.
        let device = |path: &Path| fs::metadata(path).unwrap().dev();
        assert_eq!(device(&home.build()), device(image.path()));
        assert_ne!(device(&home.build()), device(&std::env::temp_dir()));

        let outcome = home.remove_with(Removal::Trash, &FsRemover);
        assert_eq!(outcome.status, Status::Done);

        home.assert_the_rest_stays();
        let user = fs::metadata(&home.0).unwrap().uid();
        let trash = image.path().join(".Trashes").join(user.to_string());
        let mut items = names_in(&trash);
        // The system may keep notes of its own there.
        items.retain(|name| name != OsStr::new(".DS_Store"));
        assert_eq!(items, ["build"]);
        assert_whole(&trash.join("build"));
        // The system may spell the way to the volume otherwise.
        let real = |path: &Path| fs::canonicalize(path).unwrap();
        let said = outcome
            .moved_to
            .expect("the system did not say where it is");
        assert_eq!(real(&said), real(&trash.join("build")));
    }
}
