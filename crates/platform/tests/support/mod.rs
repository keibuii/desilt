//! An APFS volume of the test's own, on a disk image in a temporary folder.

use std::fs::{self, File};
use std::io::{Read, Seek};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;

/// How long one program may take.
const LIMIT: Duration = Duration::from_secs(60);
/// Held while an image is made and attached: `hdiutil create` once hung in `newfs_apfs` while
/// tests made images side by side.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A mounted volume that is detached, and its image removed, on drop.
pub struct ApfsImage {
    /// The image file, spelled as `hdiutil info` spells it.
    image: PathBuf,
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
        let image = fs::canonicalize(temp.path())
            .unwrap()
            .join("image.sparseimage");
        // A test that failed while holding it leaves nothing behind that matters here.
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        // Made before the image, so that whatever fails from here on, a `create` that ran out of
        // time too, detaches what is attached or keeps the folder.
        let attached = ApfsImage {
            image: image.clone(),
            mount: fs::canonicalize(mount).unwrap(),
            temp: Some(temp),
        };
        let create = ["create", "-size", "1g", "-type", "SPARSE", "-fs", "APFS"];
        let file = image.to_str().unwrap();
        run(
            "/usr/bin/hdiutil",
            &[&create[..], &["-volname", name, file]].concat(),
        );
        let mount = attached.mount.to_str().unwrap();
        run(
            "/usr/bin/hdiutil",
            &["attach", "-nobrowse", "-mountpoint", mount, file],
        );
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
        run("/bin/sync", &[]);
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
        let printed = run("/bin/df", &["-k", self.mount.to_str().unwrap()]);
        let line = printed.lines().nth(1).unwrap();
        let blocks: u64 = line.split_whitespace().nth(3).unwrap().parse().unwrap();
        blocks * 1024
    }

    /// Detaches what is mounted at this test's own mount point, and says whether nothing is
    /// left: no volume there and no disk of this image. It never names a disk: once freed, its
    /// number can go to another image.
    pub fn detach(&self) -> bool {
        for attempt in 0..5 {
            thread::sleep(Duration::from_millis(500 * attempt));
            if self.is_gone() {
                return true;
            }
            // Without a volume there is only the disk, which may be about to go by itself.
            if self.is_mounted() {
                let mount = self.mount.to_str().unwrap_or_default();
                // A failure shows as the volume still being there.
                let _ = output_within("/usr/bin/hdiutil", &["detach", mount], LIMIT);
            }
        }
        self.is_gone()
    }

    fn is_gone(&self) -> bool {
        !self.is_mounted() && matches!(self.attached_as(), Ok(None))
    }

    /// The first disk of this test's image, while it is attached.
    pub fn disk(&self) -> Option<String> {
        self.attached_as().unwrap()
    }

    fn attached_as(&self) -> Result<Option<String>, String> {
        let info = output_within("/usr/bin/hdiutil", &["info"], LIMIT)?;
        if !info.status.success() {
            return Err(format!("hdiutil info: {}", info.status));
        }
        let info = String::from_utf8_lossy(&info.stdout);
        // One block of lines for each image, between rulers.
        let own = info.split("\n====").find(|block| {
            block.lines().any(|line| {
                line.strip_prefix("image-path")
                    .and_then(|rest| rest.split_once(": "))
                    .is_some_and(|(_, path)| Path::new(path) == self.image)
            })
        });
        let disk = |block: &str| {
            let line = block.lines().find(|line| line.starts_with("/dev/"));
            let name = line.and_then(|line| line.split_whitespace().next());
            name.unwrap_or_default().to_owned()
        };
        Ok(own.map(disk))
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
        // Removing the folder of a mounted or attached image would remove what it holds.
        let left = self.temp.take().map(TempDir::keep);
        let mount = &self.mount;
        #[expect(clippy::print_stderr, reason = "whoever runs the test has to know")]
        {
            eprintln!(
                "could not detach the image of {mount:?}, or its disk is still attached; it is \
                 left in {left:?}"
            );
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

/// Runs a program and waits at most `limit`, after which the process group that this call
/// started is stopped. What it prints goes to files, so that nothing it leaves behind can keep
/// the test waiting on a pipe.
pub fn output_within(program: &str, arguments: &[&str], limit: Duration) -> Result<Output, String> {
    let failed = |error: std::io::Error| format!("{program}: {error}");
    let mut printed = [
        tempfile::tempfile().map_err(failed)?,
        tempfile::tempfile().map_err(failed)?,
    ];
    let child = start(program, arguments, &printed).map_err(failed)?;
    let status = wait_within(child, program, limit)?;
    let [stdout, stderr] = &mut printed;
    Ok(Output {
        status,
        stdout: contents(stdout).map_err(failed)?,
        stderr: contents(stderr).map_err(failed)?,
    })
}

#[expect(clippy::disallowed_methods, reason = "makes and reads disk images")]
fn start(program: &str, arguments: &[&str], printed: &[File; 2]) -> std::io::Result<Child> {
    Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(printed[0].try_clone()?)
        .stderr(printed[1].try_clone()?)
        .process_group(0)
        .spawn()
}

fn wait_within(mut child: Child, program: &str, limit: Duration) -> Result<ExitStatus, String> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(10));
    }
    stop_group(&child);
    // It was killed, so this reaps it and returns at once.
    let _ = child.wait();
    Err(format!(
        "{program} did not finish within {limit:?} and was stopped"
    ))
}

/// Kills the group that `child` leads. It has not been reaped, so the number is still its own.
#[expect(
    clippy::disallowed_methods,
    reason = "stops what the test itself started"
)]
fn stop_group(child: &Child) {
    let group = format!("-{}", child.id());
    // It fails only when nothing is left to stop.
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &group])
        .status();
}

fn contents(file: &mut File) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.rewind()?;
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Runs a program that has to succeed, and returns what it printed.
fn run(program: &str, arguments: &[&str]) -> String {
    let output = output_within(program, arguments, LIMIT).unwrap();
    let printed = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{program}: {printed}");
    String::from_utf8(output.stdout).unwrap()
}
