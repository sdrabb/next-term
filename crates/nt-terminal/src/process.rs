//! Asking the operating system about the program running in a terminal.
//!
//! Used to find the folder a terminal is "in", so the Code view can open
//! there (see `Terminal::working_directory`).
//!
//! We ask about the PTY's *foreground* process group first: that's what
//! the user is interacting with (a nested shell, an agent CLI, ...). If
//! that fails we fall back to the shell we started.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::PathBuf;

/// The current folder of whatever runs in the foreground of the PTY whose
/// master side is `pty`, falling back to process `shell_pid`.
pub fn foreground_working_directory(pty: &File, shell_pid: u32) -> Option<PathBuf> {
    // SAFETY: `tcgetpgrp` only reads the terminal's state; the descriptor is
    // valid for as long as `pty` is borrowed.
    let group = unsafe { libc::tcgetpgrp(pty.as_raw_fd()) };
    // A process group's id is its leader's pid; the leader may have exited,
    // in which case the shell is the next best answer.
    (group > 0)
        .then(|| working_directory_of(group))
        .flatten()
        .or_else(|| working_directory_of(shell_pid as libc::pid_t))
}

/// The current folder of process `pid`.
#[cfg(target_os = "linux")]
pub fn working_directory_of(pid: libc::pid_t) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// The current folder of process `pid`.
#[cfg(target_os = "macos")]
pub fn working_directory_of(pid: libc::pid_t) -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::mem::{MaybeUninit, size_of};

    let mut info = MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: we pass a buffer of exactly the size the call expects for
    // this "flavor"; it writes at most `size` bytes into it.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // SAFETY: the call filled the whole struct (checked above).
    let info = unsafe { info.assume_init() };
    // `vip_path` is a NUL-terminated C string, declared by libc as 32x32
    // chars for compatibility reasons; it is one contiguous buffer.
    let bytes: &[libc::c_char] = info.pvi_cdir.vip_path.as_flattened();
    // SAFETY: the buffer is NUL-terminated by the kernel (zeroed otherwise).
    let path = unsafe { CStr::from_ptr(bytes.as_ptr()) };
    let path = path.to_str().ok()?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// Other systems: not supported yet.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn working_directory_of(_pid: libc::pid_t) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_our_own_working_directory() {
        let pid = std::process::id() as libc::pid_t;
        let expected = std::env::current_dir().unwrap().canonicalize().unwrap();
        let found = working_directory_of(pid).unwrap().canonicalize().unwrap();
        assert_eq!(found, expected);
    }
}
