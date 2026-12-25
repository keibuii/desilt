//! Reads the free space and the local snapshots of the volume that holds home.

use std::ffi::{CStr, CString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use desilt_core::ports::{DiskSpace, PortError};
use desilt_core::rule::OwnerCommand;
use desilt_core::usage::Bytes;

use super::port_error;
use crate::tools::Tools;

const TMUTIL: &str = "/usr/bin/tmutil";
const TMUTIL_LIMIT: Duration = Duration::from_secs(10);
/// What `tmutil` prints above the snapshots it lists.
const HEADER: &str = "Snapshots for ";

/// The volume that holds `home`.
pub struct MacSpace {
    pub home: PathBuf,
    pub tools: Tools,
}

impl DiskSpace for MacSpace {
    fn available(&self) -> Result<Bytes, PortError> {
        let volume = statfs(&self.home).map_err(port_error)?;
        Ok(Bytes(bytes_free(volume.f_bavail, volume.f_bsize)))
    }

    /// Snapshots that any program made count, as backup tools other than Time Machine make
    /// them too.
    fn has_snapshots(&self) -> Result<bool, PortError> {
        self.snapshots_listed_by(TMUTIL)
    }
}

impl MacSpace {
    fn snapshots_listed_by(&self, tmutil: &str) -> Result<bool, PortError> {
        let command = OwnerCommand {
            program: tmutil.to_owned(),
            args: vec!["listlocalsnapshots".to_owned(), self.mount_point()?],
        };
        let listed = self.tools.capture(&command, TMUTIL_LIMIT)?;
        let is_snapshot = |line: &str| !line.is_empty() && !line.starts_with(HEADER);
        Ok(listed.lines().any(is_snapshot))
    }

    fn mount_point(&self) -> Result<String, PortError> {
        let volume = statfs(&self.home).map_err(port_error)?;
        let name: Vec<u8> = volume.f_mntonname.iter().map(|&byte| byte as u8).collect();
        let name = CStr::from_bytes_until_nul(&name)
            .ok()
            .and_then(|name| name.to_str().ok());
        let unreadable = || PortError::Other("cannot read the mount point of home".to_owned());
        name.map(str::to_owned).ok_or_else(unreadable)
    }
}

fn bytes_free(blocks: u64, block_size: u32) -> u64 {
    blocks.saturating_mul(u64::from(block_size))
}

fn statfs(path: &Path) -> io::Result<libc::statfs> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
    // SAFETY: `statfs` is a plain C struct, for which all zeros is a valid value.
    let mut volume: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` ends in a zero, and `volume` is a `statfs` of our own.
    if unsafe { libc::statfs(path.as_ptr(), &mut volume) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(volume)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::fakes::Fakes;

    const HEADER: &str = "Snapshots for disk /:";

    /// What is made of a `tmutil` that runs `body`.
    fn listed(body: &str) -> Result<bool, PortError> {
        let fake = Fakes::new();
        let tmutil = fake.script("tmutil", body);
        let space = MacSpace {
            home: fake.home.clone(),
            tools: fake.tools(),
        };
        space.snapshots_listed_by(tmutil.to_str().unwrap())
    }

    fn printing(lines: &[&str]) -> Result<bool, PortError> {
        listed(&format!("printf '%s\\n' '{}'", lines.join("' '")))
    }

    #[test]
    fn a_header_alone_means_no_snapshots() {
        assert_eq!(printing(&[HEADER]), Ok(false));
        assert_eq!(printing(&[HEADER, ""]), Ok(false));
        assert_eq!(listed("true"), Ok(false));
    }

    #[test]
    fn every_other_line_is_a_snapshot() {
        let apple = "com.apple.TimeMachine.2026-12-26-101500.local";
        let other = "com.bombich.ccc.2026-12-26-101500";
        assert_eq!(printing(&[HEADER, apple]), Ok(true));
        assert_eq!(printing(&[HEADER, other]), Ok(true));
    }

    #[test]
    fn asks_about_the_volume_that_holds_home() {
        // Both the temporary home and `/private/tmp` lie on the data volume.
        let body =
            r#"[ "$1" = listlocalsnapshots ] && [ "$2" = /System/Volumes/Data ] && [ $# = 2 ]"#;
        assert_eq!(listed(body), Ok(false));
    }

    #[test]
    fn fails_when_tmutil_fails() {
        assert!(matches!(listed("exit 1"), Err(PortError::Other(_))));
    }

    // Through the sandbox that every question goes through. It only lists.
    #[test]
    fn the_real_tmutil_answers() {
        let fake = Fakes::new();
        let space = MacSpace {
            home: fake.home.clone(),
            tools: fake.tools(),
        };
        let answer = space.has_snapshots();
        assert!(answer.is_ok(), "{answer:?}");
    }

    #[test]
    fn reports_the_free_space_of_the_volume_of_home() {
        let fake = Fakes::new();
        let space = MacSpace {
            home: fake.home.clone(),
            tools: fake.tools(),
        };
        assert!(space.available().unwrap().0 > 0);
    }

    #[test]
    fn free_space_does_not_overflow() {
        assert_eq!(bytes_free(3, 4096), 12_288);
        assert_eq!(bytes_free(u64::MAX, 4096), u64::MAX);
    }
}
