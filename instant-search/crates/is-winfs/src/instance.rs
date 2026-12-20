//! One running copy per Windows session. The first launch owns a named
//! mutex; a later launch finds it, sets a named event to ask the running
//! copy to show its window, and exits. Both names live in the session's
//! `Local\` namespace, so other users' sessions are unaffected.

use std::io;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
    WaitForSingleObject,
};
use windows::core::HSTRING;

/// The running copy. Its handles stay open for the life of the process (the
/// system closes them at exit), which is what keeps later launches out.
pub struct Instance {
    event: isize,
}

pub enum Acquire {
    /// This is the only copy; keep the [`Instance`] for the process's life.
    First(Instance),
    /// Another copy runs in this session.
    AlreadyRunning,
}

fn mutex_name(app: &str) -> HSTRING {
    HSTRING::from(format!(r"Local\{app}-instance"))
}

fn event_name(app: &str) -> HSTRING {
    HSTRING::from(format!(r"Local\{app}-show"))
}

impl Instance {
    /// Claims the session-wide name `app`.
    pub fn acquire(app: &str) -> io::Result<Acquire> {
        // SAFETY: the name is a valid NUL-terminated wide string that lives
        // across the call; default security; GetLastError is read straight
        // after CreateMutexW on the same thread, as its contract requires.
        let (_mutex, existed) = unsafe {
            let m = CreateMutexW(None, false, &mutex_name(app)).map_err(win)?;
            (m, GetLastError() == ERROR_ALREADY_EXISTS)
        };
        if existed {
            return Ok(Acquire::AlreadyRunning);
        }
        // SAFETY: as above; auto-reset event, initially not set.
        let event = unsafe { CreateEventW(None, false, false, &event_name(app)) }.map_err(win)?;
        Ok(Acquire::First(Instance {
            event: event.0 as isize,
        }))
    }

    /// Calls `show` (on a thread of its own) each time a later launch asks
    /// this copy to show its window.
    pub fn on_show_request(&self, show: impl Fn() + Send + 'static) {
        let event = self.event;
        std::thread::Builder::new()
            .name("instance-show".into())
            .spawn(move || {
                loop {
                    // SAFETY: `event` is an event handle this process owns and
                    // never closes (see `Instance`), so it stays valid here.
                    let r = unsafe { WaitForSingleObject(HANDLE(event as *mut _), INFINITE) };
                    if r != WAIT_OBJECT_0 {
                        return;
                    }
                    show();
                }
            })
            .expect("spawning the instance thread");
    }
}

/// Asks the copy already running in this session to show its window.
pub fn request_show(app: &str) -> io::Result<()> {
    // SAFETY: the name is a valid wide string for the call; the handle
    // returned is used once and dropped (closed by the OS at process exit,
    // which follows immediately).
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, false, &event_name(app)).map_err(win)?;
        SetEvent(event).map_err(win)
    }
}

fn win(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_second_claim_finds_the_first_and_can_wake_it() {
        let name = format!("isbench-test-{}", std::process::id());
        let Acquire::First(first) = Instance::acquire(&name).unwrap() else {
            panic!("the first claim should win")
        };
        assert!(matches!(
            Instance::acquire(&name).unwrap(),
            Acquire::AlreadyRunning
        ));

        let (woken, wake) = channel();
        first.on_show_request(move || {
            let _ = woken.send(());
        });
        request_show(&name).unwrap();
        wake.recv_timeout(Duration::from_secs(5))
            .expect("the first copy was not asked to show");
    }

    #[test]
    fn asking_a_copy_that_does_not_run_fails() {
        assert!(request_show(&format!("isbench-nobody-{}", std::process::id())).is_err());
    }
}
