//! An APFS volume of the test's own, on a disk image in a temporary folder.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use tempfile::TempDir;

/// A mounted volume that is detached, and its image removed, on drop.
pub struct ApfsImage {
    /// Holds the image and the mount point. `None` once it has been left behind.
    temp: Option<TempDir>,
    mount: PathBuf,
}

impl ApfsImage {
    /// A volume mounted inside its own temporary folder.
    pub fn new(name: &str) -> ApfsImage {
        let temp = tempfile::tempdir().unwrap();
        let mount = temp.path().join("volume");
        fs::create_dir(&mount).unwrap();
        ApfsImage::mounted_in(name, temp, &mount)
    }

    /// A volume mounted at `mount`, an empty folder inside `temp`. The image takes `temp`
    /// over, so that nothing around a volume is removed while it is still mounted.
    pub fn mounted_in(name: &str, temp: TempDir, mount: &Path) -> ApfsImage {
        assert!(mount.starts_with(temp.path()));
        assert!(fs::read_dir(mount).unwrap().next().is_none());
        ApfsImage::attach(name, temp, mount)
    }

    fn attach(name: &str, temp: TempDir, mount: &Path) -> ApfsImage {
        let image = temp.path().join("image.sparseimage");
        let create = ["create", "-size", "1g", "-type", "SPARSE", "-fs", "APFS"];
        run("/usr/bin/hdiutil", |command| {
            command.args(create).args(["-volname", name]).arg(&image);
        });
        // Made before attaching, so that whatever fails from here on still detaches.
        let attached = ApfsImage {
            mount: fs::canonicalize(mount).unwrap(),
            temp: Some(temp),
        };
        run("/usr/bin/hdiutil", |command| {
            command.args(["attach", "-nobrowse", "-mountpoint"]);
            command.arg(&attached.mount).arg(&image);
        });
        attached
    }

    pub fn path(&self) -> &Path {
        &self.mount
    }

    /// Removes a folder of this volume and returns how much free space that made.
    pub fn freed_by(&self, doomed: &Path) -> u64 {
        let doomed = fs::canonicalize(doomed).unwrap();
        assert!(
            doomed.starts_with(&self.mount) && doomed != self.mount,
            "{doomed:?} is not inside the volume of this test"
        );
        let before = self.settled_free_space();
        remove(&doomed);
        self.settled_free_space().saturating_sub(before)
    }

    /// The free space, once it has stopped moving.
    fn settled_free_space(&self) -> u64 {
        run("/bin/sync", |_| {});
        let (mut last, mut same) = (self.free_space(), 0);
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(300));
            let now = self.free_space();
            same = if now == last { same + 1 } else { 0 };
            if same == 5 {
                return now;
            }
            last = now;
        }
        panic!("the free space did not settle");
    }

    fn free_space(&self) -> u64 {
        let printed = run("/bin/df", |command| {
            command.arg("-k").arg(&self.mount);
        });
        let line = printed.lines().nth(1).unwrap();
        let blocks: u64 = line.split_whitespace().nth(3).unwrap().parse().unwrap();
        blocks * 1024
    }

    /// Detaches what is mounted at this test's own mount point, and says whether nothing is
    /// left there. It never names a disk: once freed, its number can go to another image.
    pub fn detach(&self) -> bool {
        for attempt in 0..5 {
            thread::sleep(Duration::from_millis(500 * attempt));
            if !self.is_mounted() {
                return true;
            }
            // A failure shows as the volume still being there.
            output("/usr/bin/hdiutil", |command| {
                command.arg("detach").arg(&self.mount);
            });
        }
        !self.is_mounted()
    }

    /// Whether a volume is mounted on the mount point. Not knowing counts as mounted.
    fn is_mounted(&self) -> bool {
        let device = |path: &Path| fs::metadata(path).map(|metadata| metadata.dev()).ok();
        let around = self.mount.parent().and_then(device);
        around.is_none() || device(&self.mount) != around
    }
}

impl Drop for ApfsImage {
    fn drop(&mut self) {
        if self.detach() {
            return;
        }
        // Removing the folder of a mounted image would remove what it holds.
        let left = self.temp.take().map(TempDir::keep);
        let mount = &self.mount;
        #[expect(clippy::print_stderr, reason = "whoever runs the test has to know")]
        {
            eprintln!("could not detach {mount:?}; its image is left in {left:?}");
        }
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "removes from the test's own volume"
)]
fn remove(folder: &Path) {
    fs::remove_dir_all(folder).unwrap();
}

#[expect(clippy::disallowed_methods, reason = "makes and reads disk images")]
fn output(program: &str, arguments: impl FnOnce(&mut Command)) -> std::process::Output {
    let mut command = Command::new(program);
    arguments(&mut command);
    command.output().unwrap()
}

/// Runs a program that has to succeed, and returns what it printed.
fn run(program: &str, arguments: impl FnOnce(&mut Command)) -> String {
    let output = output(program, arguments);
    let printed = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{program}: {printed}");
    String::from_utf8(output.stdout).unwrap()
}
