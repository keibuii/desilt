//! Whether a volume has snapshots, asked of the system itself. `man 2 fs_snapshot_create` says
//! that only root may ask, but the list is given to everyone.

use std::ffi::{CStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;

unsafe extern "C" {
    // From `<sys/snapshot.h>`; `libc` lacks it.
    fn fs_snapshot_list(
        folder: libc::c_int,
        wanted: *mut libc::attrlist,
        buffer: *mut libc::c_void,
        size: libc::size_t,
        flags: u32,
    ) -> libc::c_int;
}

/// Whether the volume that `folder` is on has no snapshot, whoever made it. `false` also when
/// the system does not say.
pub(super) fn has_none(folder: &File) -> bool {
    let count = top_of_volume(folder).and_then(|top| count_some(&top));
    count.is_ok_and(|count| count == 0)
}

fn top_of_volume(folder: &File) -> io::Result<File> {
    let top = File::open(mounted_at(folder)?)?;
    // Another volume may be mounted over it.
    if top.metadata()?.dev() != folder.metadata()?.dev() {
        return Err(io::Error::other("its volume cannot be reached"));
    }
    Ok(top)
}

/// The folder at the top of the volume that `folder` is on.
fn mounted_at(folder: &File) -> io::Result<OsString> {
    // SAFETY: `statfs` is a plain C struct, for which all zeros is a valid value.
    let mut volume: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: the descriptor is open while `folder` is borrowed, and `volume` is our own.
    if unsafe { libc::fstatfs(folder.as_raw_fd(), &mut volume) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let name = volume.f_mntonname.map(|byte| byte as u8);
    let name = CStr::from_bytes_until_nul(&name).map_err(io::Error::other)?;
    Ok(OsString::from_vec(name.to_bytes().to_vec()))
}

/// How many snapshots fit into one answer of the system, zero only when there are none.
fn count_some(top: &File) -> io::Result<libc::c_int> {
    let mut wanted = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS | libc::ATTR_CMN_NAME,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut buffer = [0_u64; 512];
    // SAFETY: the descriptor is open while `top` is borrowed, `wanted` is a whole `attrlist`
    // that outlives the call, and the system writes no more than the size of `buffer`, which is
    // the one passed.
    let count = unsafe {
        fs_snapshot_list(
            top.as_raw_fd(),
            &mut wanted,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer),
            0,
        )
    };
    if count < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    // macOS starts from a snapshot of its own volume.
    #[test]
    fn sees_the_snapshot_that_the_system_runs_from() {
        let top = File::open("/").unwrap();
        assert!(count_some(&top).unwrap() > 0);
        assert!(!has_none(&top));
    }

    #[test]
    fn does_not_rule_out_snapshots_where_the_system_does_not_say() {
        assert!(!has_none(&File::open("/dev").unwrap()));
    }

    #[test]
    fn asks_about_the_volume_and_not_about_the_folder() {
        let temp = tempfile::tempdir().unwrap();
        let folder = File::open(temp.path()).unwrap();
        // The folder itself is not the top of a volume, for which the system has no answer.
        assert!(count_some(&folder).is_err());
        assert!(count_some(&top_of_volume(&folder).unwrap()).is_ok());
    }
}
