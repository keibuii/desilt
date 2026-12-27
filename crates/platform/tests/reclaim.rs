//! What the meter predicts against what removing really frees, on APFS volumes of its own.

#![cfg(target_os = "macos")]

// Clippy allows `unwrap` in test helpers only inside an item marked like this.
#[cfg(test)]
mod support;

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::{Seek, SeekFrom, Write};
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::support::{ApfsImage, formatters, output_within};
    use desilt_core::guard::approve;
    use desilt_core::ports::{FoundFolders, Measurement, PathInspector, ProjectFinder, UsageMeter};
    use desilt_core::rule::FolderSigns;
    use desilt_core::usage::Reclaimable;
    use desilt_platform::macos::meter::MacMeter;
    use desilt_platform::macos::paths::{MacPaths, policy_for};
    use desilt_platform::macos::projects::MacProjects;

    const LIMIT: Duration = Duration::from_secs(60);
    const MIB: u64 = 1 << 20;
    const SIZE: u64 = 100 * MIB;

    /// A volume with a home on it: a cache folder to remove, and a folder that stays.
    struct Volume {
        image: ApfsImage,
        selected: PathBuf,
        kept: PathBuf,
    }

    impl Volume {
        fn new(name: &str) -> Volume {
            let image = ApfsImage::new(name);
            let selected = image.path().join("home/Library/Caches/selected");
            let kept = image.path().join("home/kept");
            fs::create_dir_all(&selected).unwrap();
            fs::create_dir_all(&kept).unwrap();
            Volume {
                image,
                selected,
                kept,
            }
        }

        fn measure(&self) -> Measurement {
            measure(&self.image.path().join("home"), &self.selected)
        }

        /// Removes the cache and holds what was predicted against what that freed. `expected`
        /// is `at_least` and `likely` in MiB.
        fn check(&self, expected: (u64, u64), freed_mib: u64) {
            let predicted = self.measure().usage.reclaimable();
            let freed = self.image.freed_by(&self.selected);
            report(predicted, freed);
            assert!(
                freed + 4 * MIB >= predicted.at_least.0,
                "at_least must never exceed what is freed"
            );
            assert!(predicted.at_least.0.abs_diff(expected.0 * MIB) <= MIB);
            assert!(predicted.likely.0.abs_diff(expected.1 * MIB) <= MIB);
            assert!(freed.abs_diff(freed_mib * MIB) <= 4 * MIB);
            assert_eq!(predicted.unmeasured.0, 0);
        }
    }

    fn measure(home: &Path, selected: &Path) -> Measurement {
        let paths = MacPaths {
            home: home.to_owned(),
        };
        let facts = paths.facts(selected).unwrap();
        let approved = approve(facts, &policy_for(home).unwrap()).unwrap();
        MacMeter::default().measure(&approved).unwrap()
    }

    #[expect(
        clippy::print_stderr,
        reason = "the measured numbers, with --nocapture"
    )]
    fn report(predicted: Reclaimable, freed: u64) {
        let (at_least, likely) = (predicted.at_least.0, predicted.likely.0);
        eprintln!("at_least {at_least} likely {likely} freed {freed}");
    }

    /// Bytes that no other call with another `seed` produces, so that nothing is shared by chance.
    fn noise(length: u64, seed: u64) -> Vec<u8> {
        let mut state = seed * 2_654_435_761 + 1;
        let mut bytes = Vec::with_capacity(length as usize);
        while (bytes.len() as u64) < length {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            bytes.extend(state.to_le_bytes());
        }
        bytes
    }

    fn write(file: &Path) {
        fs::write(file, noise(SIZE, 1)).unwrap();
    }

    #[expect(clippy::disallowed_methods, reason = "`cp -c` asks for a clone")]
    fn clone(from: &Path, to: &Path) {
        let mut command = std::process::Command::new("/bin/cp");
        assert!(
            command
                .arg("-c")
                .args([from, to])
                .status()
                .unwrap()
                .success()
        );
    }

    /// Overwrites 10 MiB in the middle of a file.
    fn edit(file: &Path) {
        let mut file = File::options().write(true).open(file).unwrap();
        file.seek(SeekFrom::Start(40 * MIB)).unwrap();
        file.write_all(&noise(10 * MIB, 2)).unwrap();
        file.sync_all().unwrap();
    }

    /// A volume mounted below the folder that is searched: a rule is neither told about its
    /// mount point nor about anything on it.
    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn stays_on_the_volume() {
        let temp = tempfile::tempdir().unwrap();
        let mount = temp.path().join("code/mounted");
        fs::create_dir_all(&mount).unwrap();
        let root = fs::canonicalize(temp.path().join("code")).unwrap();
        let image = ApfsImage::mounted_in("dc-projects-mount", temp, &mount);
        fs::create_dir_all(image.path().join("app/target")).unwrap();
        fs::write(image.path().join("app/Cargo.toml"), "x").unwrap();
        let search = |name: &str| {
            let signs = [FolderSigns {
                names: vec![name.to_owned()],
                beside: Vec::new(),
                marks: Vec::new(),
                known: None,
            }];
            MacProjects::default().find(&root, &signs)
        };

        // Not gone into, and not reported itself.
        for name in ["target", "mounted"] {
            assert_eq!(search(name), Ok(FoundFolders::default()), "{name}");
        }
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn both_clones_selected() {
        let volume = Volume::new("dc-both");
        let original = volume.selected.join("a");
        write(&original);
        clone(&original, &volume.selected.join("b"));

        volume.check((0, 100), 100);
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn two_clones_selected_and_an_edited_one_kept() {
        let volume = Volume::new("dc-edited-outside");
        let original = volume.selected.join("a");
        write(&original);
        clone(&original, &volume.selected.join("b"));
        clone(&original, &volume.kept.join("c"));
        edit(&volume.kept.join("c"));

        // `likely` is wrong here, which is why only `at_least` is promised.
        volume.check((0, 100), 10);
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn one_clone_selected_and_an_edited_one_kept() {
        let volume = Volume::new("dc-one-of-two");
        let original = volume.selected.join("a");
        write(&original);
        clone(&original, &volume.kept.join("c"));
        edit(&volume.kept.join("c"));

        volume.check((10, 10), 10);
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn an_original_and_its_edited_clone_selected() {
        let volume = Volume::new("dc-both-edited");
        let original = volume.selected.join("a");
        write(&original);
        clone(&original, &volume.selected.join("b"));
        edit(&volume.selected.join("b"));

        volume.check((20, 20), 110);
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn a_resource_fork() {
        let volume = Volume::new("dc-resource-fork");
        let file = volume.selected.join("a");
        fs::write(&file, "x").unwrap();
        write(&file.join("..namedfork/rsrc"));

        // Too little is promised, as macOS leaves the fork out of the private size.
        volume.check((0, 0), 100);
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn a_resource_fork_shared_with_a_clone_kept() {
        let volume = Volume::new("dc-shared-fork");
        let file = volume.selected.join("a");
        fs::write(&file, "").unwrap();
        write(&file.join("..namedfork/rsrc"));
        clone(&file, &volume.kept.join("a"));

        volume.check((0, 0), 0);
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn a_hard_link_kept() {
        let volume = Volume::new("dc-hard-link");
        let original = volume.selected.join("a");
        write(&original);
        fs::hard_link(&original, volume.kept.join("a")).unwrap();

        volume.check((0, 0), 0);
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn an_image_that_is_already_detached_is_done() {
        let image = ApfsImage::new("dc-detached");
        let temp = image.path().parent().unwrap().to_owned();
        assert!(image.detach());

        drop(image);

        assert!(!temp.exists(), "the image was left behind");
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn a_disk_left_without_its_volume_is_detached() {
        let image = ApfsImage::new("dc-attached");
        let unmount = ["unmount", image.path().to_str().unwrap()];
        let unmounted = output_within("/usr/sbin/diskutil", &unmount, LIMIT).unwrap();
        assert!(unmounted.status.success(), "{unmounted:?}");

        assert!(image.disk().is_some(), "the disk went with its volume");

        assert!(image.detach());

        assert_eq!(image.disk(), None);
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn an_image_in_use_is_not_done() {
        let image = ApfsImage::new("dc-in-use");
        let open = fs::File::create(image.path().join("open")).unwrap();

        let patience = Duration::from_secs(2);
        assert!(!image.detach_within(patience), "a file on it is open");

        assert!(image.disk().is_some());
        drop(open);
        assert!(image.detach());
    }

    #[test]
    fn only_the_formatter_of_this_volume_is_picked_out() {
        let tool = "/System/Library/Filesystems/apfs.fs/Contents/Resources/newfs_apfs";
        let listing = format!(
            "  101 {tool} -i -v dc-inner-77 /dev/rdisk6s1\n\
             102 {tool} -i -v dc-other-77 /dev/rdisk7s1\n\
             103 {tool} -i -v dc-inner-771 /dev/rdisk8s1\n\
             104 /bin/zsh -c newfs_apfs -v dc-inner-77\n\
             105 /usr/bin/hdiutil create -volname dc-inner-77 /x/image\n\
             106 {tool} -i dc-inner-77 -v\n\
             107 /sbin/newfs_apfs -v dc-inner-77\n"
        );
        assert_eq!(formatters(&listing, "dc-inner-77"), [101, 107]);
        assert!(formatters("", "dc-inner-77").is_empty());
    }

    #[test]
    fn a_program_that_hangs_is_stopped_with_its_group() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("pid");
        let script = format!("sleep 30 & echo $! > '{}'; wait", file.display());
        let start = Instant::now();

        let ran = output_within("/bin/sh", &["-c", &script], Duration::from_millis(500));

        assert!(ran.unwrap_err().contains("did not finish"));
        assert!(start.elapsed() < Duration::from_secs(5));
        let child = fs::read_to_string(file).unwrap();
        let stopped = (0..100).any(|_| {
            thread::sleep(Duration::from_millis(10));
            let listed = output_within("/bin/ps", &["-p", child.trim()], LIMIT);
            !listed.unwrap().status.success()
        });
        assert!(stopped, "{child} still runs");
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn does_not_enter_another_volume() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let selected = home.join("Library/Caches/selected");
        let mount = selected.join("sub/mounted");
        fs::create_dir_all(&mount).unwrap();
        let image = ApfsImage::mounted_in("dc-inner", temp, &mount);
        fs::create_dir(image.path().join(".git")).unwrap();
        fs::write(image.path().join("big"), noise(SIZE, 3)).unwrap();
        let device = |path: &Path| fs::metadata(path).unwrap().dev();
        assert_ne!(device(&mount), device(&selected));

        let found = measure(&home, &selected);

        assert_eq!(found.unreadable, 1);
        assert!(!found.contains_repository);
        assert_eq!(found.usage.allocated().0, 0);
    }
}
