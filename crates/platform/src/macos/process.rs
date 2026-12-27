//! The calls on processes that the standard library does not offer.

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

/// Kills every process of the group that `leader` leads. The leader must not have been reaped,
/// or its id could name another group by now.
pub(crate) fn kill_group(leader: u32) {
    // 0 and 1 would name the own group and every process there is.
    let Some(group) = i32::try_from(leader).ok().filter(|&id| id > 1) else {
        return;
    };
    // SAFETY: `kill` takes two numbers and touches no memory.
    // The result is dropped: it fails only when nothing in the group can be signalled any more.
    unsafe { libc::kill(-group, libc::SIGKILL) };
}

/// Whether the child `pid` has exited. It is not reaped, so its id stays taken.
pub(crate) fn has_exited(pid: u32) -> io::Result<bool> {
    // SAFETY: `siginfo_t` is a plain C struct, for which all zeros is a valid value.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` is a `siginfo_t` of our own, which lives through the call.
    let result = unsafe { libc::waitid(libc::P_PID, pid, &mut info, options) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    // It stays 0 while the child runs.
    Ok(info.si_pid != 0)
}

/// The most bytes of arguments and environment that macOS keeps for a process: `kern.argmax`.
const ARGUMENTS_LIMIT: usize = 1 << 20;

/// The ids of every process there is.
pub(crate) fn all_pids() -> io::Result<Vec<i32>> {
    // SAFETY: with no buffer it only counts.
    let expected = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    // Some more, for those that start in between.
    let room = usize::try_from(expected).unwrap_or(0) + 64;
    fill_growing(room, |pids| {
        let size = i32::try_from(size_of_val(pids)).map_err(io::Error::other)?;
        // SAFETY: `pids` is writable for `size` bytes, and it writes no more than that.
        let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
        // It returns 0 when it fails, and there is always a process: this one.
        match usize::try_from(filled) {
            Ok(filled) if filled > 0 => Ok(filled),
            _ => Err(io::Error::last_os_error()),
        }
    })
}

/// Calls `fill` with more room until not all of it is used. A full buffer may have left some out.
fn fill_growing(
    mut room: usize,
    mut fill: impl FnMut(&mut [i32]) -> io::Result<usize>,
) -> io::Result<Vec<i32>> {
    loop {
        let mut pids = vec![0; room];
        let filled = fill(&mut pids)?;
        if filled < room {
            pids.truncate(filled);
            return Ok(pids);
        }
        room *= 2;
    }
}

/// The file that `pid` runs. `ENOENT` when that file has been removed.
pub(crate) fn executable_path(pid: i32) -> io::Result<PathBuf> {
    let mut path = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let size = libc::PROC_PIDPATHINFO_MAXSIZE as u32;
    // SAFETY: `path` is writable for `size` bytes.
    let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), size) };
    match usize::try_from(length) {
        Ok(length) if length > 0 => {
            path.truncate(length);
            Ok(PathBuf::from(OsString::from_vec(path)))
        }
        _ => Err(io::Error::last_os_error()),
    }
}

/// The current folder of `pid`, as a real path. `EPERM` for a process of another user, `ESRCH`
/// for one that has ended.
pub(crate) fn current_folder(pid: i32) -> io::Result<PathBuf> {
    // SAFETY: `proc_vnodepathinfo` is a plain C struct, for which all zeros is a valid value.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_vnodepathinfo>() as i32;
    let buffer = std::ptr::from_mut(&mut info).cast();
    // SAFETY: `buffer` is a `proc_vnodepathinfo` of our own, of `size` bytes.
    let written = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, buffer, size) };
    if written != size {
        return Err(io::Error::last_os_error());
    }
    // `libc` declares the one array of `MAXPATHLEN` bytes as 32 of 32.
    let path = until_nul(info.pvi_cdir.vip_path.as_flattened());
    if path.is_empty() {
        return Err(io::Error::other("its current folder has no path"));
    }
    Ok(PathBuf::from(OsString::from_vec(path)))
}

/// What the system tells about a process besides its file.
pub(crate) struct ProcessInfo {
    pub uid: u32,
    /// At most 31 bytes.
    pub name: Vec<u8>,
    pub is_zombie: bool,
}

/// `EPERM` for a process of another user, `ESRCH` for one that has ended.
pub(crate) fn info(pid: i32) -> io::Result<ProcessInfo> {
    // SAFETY: `proc_bsdinfo` is a plain C struct, for which all zeros is a valid value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    let buffer = std::ptr::from_mut(&mut info).cast();
    // SAFETY: `buffer` is a `proc_bsdinfo` of our own, of `size` bytes.
    let written = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, buffer, size) };
    if written != size {
        return Err(io::Error::last_os_error());
    }
    // `pbi_comm` is cut after 15 bytes, and `pbi_name` may be empty.
    let name = match until_nul(&info.pbi_name) {
        name if name.is_empty() => until_nul(&info.pbi_comm),
        name => name,
    };
    Ok(ProcessInfo {
        uid: info.pbi_uid,
        name,
        is_zombie: info.pbi_status == libc::SZOMB,
    })
}

fn until_nul(text: &[libc::c_char]) -> Vec<u8> {
    let bytes = text.iter().map(|&byte| byte as u8);
    bytes.take_while(|&byte| byte != 0).collect()
}

/// Fills `buffer` with the arguments of `pid`, as `KERN_PROCARGS2` lays them out.
pub(crate) fn arguments(pid: i32, buffer: &mut Vec<u8>) -> io::Result<()> {
    buffer.resize(ARGUMENTS_LIMIT, 0);
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size = buffer.len();
    let data = buffer.as_mut_ptr().cast();
    // SAFETY: `name` holds 3 numbers, `buffer` is writable for `size` bytes, and nothing is
    // set.
    let result = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            3,
            data,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    // What does not fit is cut off at the front, and a buffer that is full is the only sign.
    // Test: refuses_arguments_that_may_be_cut.
    if size >= ARGUMENTS_LIMIT {
        return Err(io::Error::other("its arguments may be cut"));
    }
    buffer.truncate(size);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};

    use super::*;

    /// A process of the test's own, stopped by its handle.
    struct Started(Child);

    impl Drop for Started {
        fn drop(&mut self) {
            // Both fail only when it is gone already.
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A link to `bash` under a long path. The system keeps the path that was run beside the
    /// arguments, and does not count it against their limit.
    fn shell_under_a_long_path(folder: &Path) -> PathBuf {
        let deep: PathBuf = std::iter::repeat_n("d".repeat(200), 4).collect();
        let shell = folder.join(deep).join("shell");
        fs::create_dir_all(shell.parent().unwrap()).unwrap();
        symlink("/bin/bash", &shell).unwrap();
        shell
    }

    /// Starts `shell` to wait for input, with an argument of `length` bytes. `None` when that
    /// is too much to start.
    #[expect(clippy::disallowed_methods, reason = "a test starts what it reads")]
    fn with_argument(shell: &Path, length: usize) -> Option<Started> {
        let child = Command::new(shell)
            .args(["-c", "read line", &"x".repeat(length)])
            .env_clear()
            .stdin(Stdio::piped())
            .spawn();
        child.ok().map(Started)
    }

    // Close to the limit the system returns only the end of the area, without saying so.
    #[test]
    fn refuses_arguments_that_may_be_cut() {
        let folder = tempfile::tempdir().unwrap();
        let shell = shell_under_a_long_path(folder.path());
        let mut lengths = (0..256).map(|step| ARGUMENTS_LIMIT - step * 128);
        let largest = lengths
            .find_map(|length| with_argument(&shell, length))
            .unwrap();

        let read = arguments(largest.0.id() as i32, &mut Vec::new());

        let error = read.unwrap_err().to_string();
        assert!(error.contains("may be cut"), "{error}");
    }

    #[test]
    fn reads_its_own_current_folder() {
        let folder = current_folder(std::process::id() as i32).unwrap();

        let expected = fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
        assert_eq!(folder, expected);
    }

    // So a program left behind in a folder that is gone does not make every look fail.
    #[test]
    #[expect(clippy::disallowed_methods, reason = "a test removes what it made")]
    fn a_removed_current_folder_keeps_its_last_path() {
        let temp = tempfile::tempdir().unwrap();
        let folder = fs::canonicalize(temp.path()).unwrap().join("around/gone");
        fs::create_dir_all(&folder).unwrap();
        let mut command = Command::new("/bin/cat");
        let command = command.current_dir(&folder).stdin(Stdio::piped());
        let cat = Started(command.spawn().unwrap());

        fs::remove_dir(&folder).unwrap();
        fs::remove_dir(folder.parent().unwrap()).unwrap();

        assert_eq!(current_folder(cat.0.id() as i32).unwrap(), folder);
    }

    #[test]
    fn asks_again_with_more_room_until_the_list_fits() {
        let mut rooms = Vec::new();
        let listed = fill_growing(2, |pids| {
            rooms.push(pids.len());
            let filled = pids.len().min(5);
            pids[..filled].fill(7);
            Ok(filled)
        });
        assert_eq!(listed.unwrap(), vec![7; 5]);
        assert_eq!(rooms, [2, 4, 8]);
    }
}
