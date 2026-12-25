//! The calls on a child process that the standard library does not offer.

use std::io;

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
