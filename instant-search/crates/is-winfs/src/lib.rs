//! The thin `unsafe` Win32 layer: volume handles, `DeviceIoControl` calls
//! (FILE_LAYOUT, USN enumeration, journal reads), and the buffers they fill.
//!
//! Rules (docs/ASSESSMENT.md §5):
//! - This is the only crate allowed `unsafe`. Every `unsafe` block carries a
//!   `// SAFETY:` comment (enforced by clippy).
//! - It never interprets record contents. It hands raw bytes to `is-core`,
//!   whose parsers can be tested, fuzzed and proved on any OS.
//! - It depends on nothing else in the workspace (enforced by cargo-deny).
//!
//! The crate is empty on other operating systems.
#![cfg(windows)]

use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::ptr;

use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;

pub mod apps;
pub mod instance;
pub mod job;
pub mod process;

/// Marks an open file sparse (`FSCTL_SET_SPARSE`), so extending it later
/// with [`File::set_len`] allocates no clusters. The file must be open for
/// writing. Used by the benchmark dataset generator to give files realistic
/// sizes without using the disk space.
pub fn set_sparse(file: &File) -> io::Result<()> {
    let mut returned = 0u32;
    // SAFETY: the handle comes from `file`, which stays open for the whole
    // call. FSCTL_SET_SPARSE with no input buffer sets the sparse flag and
    // writes no output, so both buffers are null with length 0, and
    // `returned` is a valid out-pointer. No OVERLAPPED: the call is
    // synchronous on a handle opened by std (not for overlapped I/O).
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            ptr::null(),
            0,
            ptr::null_mut(),
            0,
            &mut returned,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
