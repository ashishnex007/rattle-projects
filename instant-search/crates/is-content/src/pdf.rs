//! PDF text through a separate worker process, `is-extract`.
//!
//! PDF parsers are where crashes, endless loops and memory blow-ups on
//! damaged or hostile files come from (docs/ASSESSMENT.md §10, risk 7), so
//! none of that happens in our process: the worker parses, and if it takes
//! longer than [`TIMEOUT`] on one file, or dies, it is killed and started
//! again for the next file. Only the bad file is lost.
//!
//! Protocol, one file at a time: we write the path and a newline to its
//! stdin; it answers `OK <bytes>\n` followed by that many bytes of UTF-8
//! text, or `ERR <message>\n`.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

/// Longest one PDF may take.
pub const TIMEOUT: Duration = Duration::from_secs(20);
/// Larger PDFs are skipped (they are usually scans: pictures, no text).
pub const MAX_PDF_BYTES: u64 = 64 * 1024 * 1024;
/// Most text accepted back from the worker for one file.
const MAX_REPLY_BYTES: usize = 16 * 1024 * 1024;

/// The worker's executable name.
pub const WORKER: &str = if cfg!(windows) {
    "is-extract.exe"
} else {
    "is-extract"
};

/// Where the worker is: `IS_EXTRACT_EXE` if set, else beside the running
/// program (or one folder up, where test binaries live).
pub fn worker_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("IS_EXTRACT_EXE") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    let here = exe.parent()?;
    [here.join(WORKER), here.parent()?.join(WORKER)]
        .into_iter()
        .find(|p| p.is_file())
}

/// One answer from the worker.
enum Reply {
    Text(String),
    Failed(String),
}

struct Worker {
    child: Child,
    stdin: ChildStdin,
    replies: Receiver<io::Result<Reply>>,
}

impl Worker {
    fn start(exe: &Path, env: &[(OsString, OsString)]) -> io::Result<Worker> {
        let mut command = Command::new(exe);
        command
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let (send, replies) = channel();
        std::thread::Builder::new()
            .name("is-extract-reader".into())
            .spawn(move || {
                let mut out = BufReader::new(stdout);
                loop {
                    let reply = read_reply(&mut out);
                    let failed = reply.is_err();
                    if send.send(reply).is_err() || failed {
                        return; // we were dropped, or the stream is unusable
                    }
                }
            })?;
        Ok(Worker {
            child,
            stdin,
            replies,
        })
    }

    fn ask(&mut self, path: &Path, timeout: Duration) -> io::Result<Reply> {
        writeln!(self.stdin, "{}", path.display())?;
        self.stdin.flush()?;
        match self.replies.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(RecvTimeoutError::Timeout) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("no answer in {:.0} s", timeout.as_secs_f64()),
            )),
            Err(RecvTimeoutError::Disconnected) => Err(io::Error::other("the PDF worker stopped")),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Reads one `OK <n>\n<bytes>` or `ERR <message>\n` reply. Anything else
/// means the stream is out of step and the worker must be replaced.
fn read_reply(out: &mut impl BufRead) -> io::Result<Reply> {
    let mut header = String::new();
    if out.read_line(&mut header)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the PDF worker closed its output",
        ));
    }
    let header = header.trim_end();
    if let Some(message) = header.strip_prefix("ERR ") {
        return Ok(Reply::Failed(message.to_string()));
    }
    let len: usize = header
        .strip_prefix("OK ")
        .and_then(|n| n.parse().ok())
        .filter(|&n| n <= MAX_REPLY_BYTES)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("bad reply header {header:?}"),
            )
        })?;
    let mut bytes = vec![0; len];
    out.read_exact(&mut bytes)?;
    Ok(Reply::Text(String::from_utf8_lossy(&bytes).into_owned()))
}

/// Writes one reply in the format [`read_reply`] expects (used by the worker).
pub fn write_reply(out: &mut impl Write, result: Result<&str, &str>) -> io::Result<()> {
    match result {
        Ok(text) => {
            let text = &text[..floor_char_boundary(text, MAX_REPLY_BYTES)];
            write!(out, "OK {}\n{text}", text.len())?;
        }
        Err(message) => writeln!(out, "ERR {}", message.replace(['\r', '\n'], " "))?,
    }
    out.flush()
}

fn floor_char_boundary(s: &str, max: usize) -> usize {
    if s.len() <= max {
        return s.len();
    }
    (0..=max)
        .rev()
        .find(|&i| s.is_char_boundary(i))
        .unwrap_or(0)
}

/// PDF extraction for a run of files: starts the worker on first use and
/// replaces it after a timeout or crash.
pub struct Pdfs {
    /// The worker to run; found beside this program when `None`.
    exe: Option<PathBuf>,
    timeout: Duration,
    env: Vec<(OsString, OsString)>,
    worker: Option<Worker>,
}

impl Default for Pdfs {
    fn default() -> Pdfs {
        Pdfs {
            exe: None,
            timeout: TIMEOUT,
            env: Vec::new(),
            worker: None,
        }
    }
}

impl Pdfs {
    /// A given worker, timeout and extra environment for the worker process
    /// (tests use `IS_EXTRACT_SIMULATE_HANG`).
    pub fn with_worker(exe: PathBuf, timeout: Duration, env: Vec<(OsString, OsString)>) -> Pdfs {
        Pdfs {
            exe: Some(exe),
            timeout,
            env,
            worker: None,
        }
    }

    /// The PDF's text; `Ok(Err(message))` when the parser gave up on it.
    pub fn extract(&mut self, path: &Path) -> io::Result<Result<String, String>> {
        if path.as_os_str().to_string_lossy().contains(['\n', '\r']) {
            return Ok(Err("path contains a line break".into()));
        }
        if self.worker.is_none() {
            let exe = self.exe.clone().or_else(worker_path).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{WORKER} not found beside this program"),
                )
            })?;
            self.worker = Some(Worker::start(&exe, &self.env)?);
        }
        let worker = self.worker.as_mut().expect("started above");
        match worker.ask(path, self.timeout) {
            Ok(Reply::Text(text)) => Ok(Ok(text)),
            Ok(Reply::Failed(message)) => Ok(Err(message)),
            Err(e) => {
                // Timed out, crashed or out of step: start afresh next time.
                self.worker = None;
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_round_trip() {
        let mut wire = Vec::new();
        write_reply(&mut wire, Ok("line one\nline two é")).unwrap();
        write_reply(&mut wire, Err("bad xref\ntable")).unwrap();
        let mut r = io::Cursor::new(wire);
        assert!(
            matches!(read_reply(&mut r).unwrap(), Reply::Text(t) if t == "line one\nline two é")
        );
        assert!(matches!(read_reply(&mut r).unwrap(), Reply::Failed(m) if m == "bad xref table"));
        assert_eq!(
            read_reply(&mut r).err().map(|e| e.kind()),
            Some(io::ErrorKind::UnexpectedEof)
        );
    }

    #[test]
    fn stray_output_is_detected_not_misread() {
        let mut r = io::Cursor::new(b"debug: parsing page 1\nOK 2\nhi".to_vec());
        assert_eq!(
            read_reply(&mut r).err().map(|e| e.kind()),
            Some(io::ErrorKind::InvalidData)
        );
        let mut r = io::Cursor::new(format!("OK {}\n", MAX_REPLY_BYTES + 1).into_bytes());
        assert!(read_reply(&mut r).is_err(), "oversized reply refused");
    }

    #[test]
    fn long_text_is_cut_on_a_character_boundary() {
        let s = "é".repeat(10);
        assert_eq!(floor_char_boundary(&s, 5), 4);
        assert_eq!(floor_char_boundary(&s, 100), s.len());
    }
}
