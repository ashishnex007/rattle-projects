//! Tying child processes to this one: a job object that Windows closes when
//! this process ends, however it ends (quit, crash, Task Manager), killing
//! every process in it. Processes those children start later join the job
//! too.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::process::Child;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::core::PCWSTR;

/// A job whose processes die when it is closed: when this value is dropped,
/// or when this process exits, whichever comes first.
pub struct KillOnClose {
    job: isize,
}

impl KillOnClose {
    pub fn new() -> io::Result<KillOnClose> {
        // SAFETY: an unnamed job with default security; the handle is owned
        // by the returned value, which closes it exactly once (Drop).
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(win)?;
        let owned = KillOnClose {
            job: job.0 as isize,
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is a valid JOBOBJECT_EXTENDED_LIMIT_INFORMATION and
        // the size passed is its exact size; the job handle is open.
        unsafe {
            SetInformationJobObject(
                owned.handle(),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(win)?;
        Ok(owned)
    }

    /// Puts `child` (and whatever it starts from now on) in the job.
    pub fn assign(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are open for the call: the job by `self`, the
        // process by `child` (std keeps it until the Child is dropped).
        unsafe { AssignProcessToJobObject(self.handle(), HANDLE(child.as_raw_handle())) }
            .map_err(win)
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.job as *mut _)
    }
}

impl Drop for KillOnClose {
    fn drop(&mut self) {
        // SAFETY: the handle was opened in `new` and is closed only here.
        let _ = unsafe { CloseHandle(self.handle()) };
    }
}

fn win(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::*;

    /// A process that would run for a minute.
    fn long_running() -> Child {
        Command::new("ping.exe")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn exits_within(child: &mut Child, limit: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < limit {
            if child.try_wait().unwrap().is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn closing_the_job_kills_its_processes() {
        let mut child = long_running();
        let job = KillOnClose::new().unwrap();
        job.assign(&child).unwrap();
        assert!(
            !exits_within(&mut child, Duration::from_millis(300)),
            "it ran on its own"
        );
        drop(job);
        assert!(
            exits_within(&mut child, Duration::from_secs(5)),
            "the job did not kill it"
        );
    }

    #[test]
    fn processes_outside_the_job_are_left_alone() {
        let mut outside = long_running();
        drop(KillOnClose::new().unwrap());
        assert!(!exits_within(&mut outside, Duration::from_millis(500)));
        let _ = outside.kill();
        let _ = outside.wait();
    }
}
