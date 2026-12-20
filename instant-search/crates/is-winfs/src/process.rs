//! Process-wide settings for background work.

use std::io;

use windows::Win32::System::Threading::{
    GetCurrentProcess, IDLE_PRIORITY_CLASS, PROCESS_MODE_BACKGROUND_BEGIN, SetPriorityClass,
};

/// Puts this process in the background: Windows' background mode, which
/// lowers its disk and memory priority, then idle CPU priority, so the user's
/// own work always goes first. Child processes started afterwards inherit the
/// idle priority class.
///
/// The order matters: entering background mode after setting the idle class
/// put the class back to normal (measured: base priority 8 instead of 4).
pub fn run_in_background() -> io::Result<()> {
    // SAFETY: GetCurrentProcess returns a pseudo-handle that is always valid
    // for the calling process and needs no closing; SetPriorityClass only
    // changes this process's scheduling.
    unsafe {
        let me = GetCurrentProcess();
        SetPriorityClass(me, PROCESS_MODE_BACKGROUND_BEGIN)
            .map_err(|e| io::Error::other(e.to_string()))?;
        SetPriorityClass(me, IDLE_PRIORITY_CLASS).map_err(|e| io::Error::other(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    /// Changes the priority of the test process itself, so it runs alone:
    /// `cargo test -p is-winfs -- --ignored`.
    #[test]
    #[ignore]
    fn background_mode_can_be_entered() {
        super::run_in_background().unwrap();
    }
}
