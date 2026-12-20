//! Client for goz's filename engine, `gozd` (docs/decisions/0001).
//!
//! `gozd` runs elevated as a Windows service and answers on the named pipe
//! `\\.\pipe\goz-v1`. Requests are length-prefixed JSON; replies are tagged
//! frames, JSON for control messages and a compact binary body for result
//! pages. All encoding and decoding is goz's own (`goz-core::proto`), so this
//! crate only drives the exchange.
//!
//! [`Client`] works over any byte stream, so the exchange is tested on every
//! OS against an in-memory server. [`Client::connect`] (Windows only) opens
//! the real pipe and, before sending anything, checks that the pipe belongs
//! to the elevated daemon (owner SYSTEM or Administrators), as goz's own CLI
//! does: a local user could otherwise create the pipe first and serve false
//! results.

use std::fmt;
use std::io::{self, Read, Write};

use goz_core::proto::{
    DaemonStatus, FrameDecoder, MAX_SERVER_FRAME, PROTO_VERSION, QueryRequest, Request, Response,
    decode_response_frame, encode_request,
};
use goz_core::types::{SortDir, SortKey, SortSpec};

pub use goz_core::proto::{QueryResults, ResultItem, VolumeStatus};

/// Name this client gives itself in `Hello`.
const CLIENT_NAME: &str = concat!("instantsearch/", env!("CARGO_PKG_VERSION"));

#[derive(Debug)]
pub enum Error {
    /// No `gozd` is listening: the service is not installed or not running.
    NotRunning,
    /// Something is listening on the pipe, but it is not the elevated daemon.
    Untrusted,
    /// `gozd` refused the request, with its reason.
    Refused {
        code: String,
        message: String,
    },
    /// `gozd` sent something this client cannot use.
    Protocol(String),
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotRunning => write!(
                f,
                "the goz service is not running (install it with `gozd install`)"
            ),
            Error::Untrusted => write!(
                f,
                "the goz pipe is not owned by the elevated goz service; refusing to use it"
            ),
            Error::Refused { code, message } => {
                write!(f, "goz refused the request ({code}): {message}")
            }
            Error::Protocol(m) => write!(f, "unexpected reply from goz: {m}"),
            Error::Io(e) => write!(f, "talking to goz: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// What `gozd` says about itself in reply to `Hello`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    pub server: String,
    pub proto: u16,
    /// False while volumes are still being indexed for the first time.
    pub ready: bool,
    /// Optional protocol features this daemon understands (e.g. `watch`).
    pub features: Vec<String>,
}

/// One connection to `gozd`. Requests are answered in order.
pub struct Client<T> {
    io: T,
    decoder: FrameDecoder,
    buf: Vec<u8>,
}

#[cfg(windows)]
impl Client<std::fs::File> {
    /// Opens `gozd`'s pipe and checks it belongs to the elevated daemon.
    pub fn connect() -> Result<Self, Error> {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsHandle;

        // Anonymous impersonation level: a server cannot act as this client.
        const SECURITY_SQOS_PRESENT: u32 = 0x0010_0000;
        const ERROR_FILE_NOT_FOUND: i32 = 2;
        const ERROR_PATH_NOT_FOUND: i32 = 3;
        const ERROR_PIPE_BUSY: i32 = 231;

        let mut attempts = 0;
        let pipe = loop {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(SECURITY_SQOS_PRESENT)
                .open(goz_core::proto::PIPE_NAME)
            {
                Ok(pipe) => break pipe,
                Err(e) => match e.raw_os_error() {
                    Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => {
                        return Err(Error::NotRunning);
                    }
                    // gozd recreates its listening instance after each accept, so
                    // a burst of clients can briefly find none free.
                    Some(ERROR_PIPE_BUSY) if attempts < 20 => {
                        attempts += 1;
                        std::thread::sleep(std::time::Duration::from_millis(25));
                    }
                    _ => return Err(Error::Io(e)),
                },
            }
        };
        match goz_winfs::pipe_server_is_trusted(pipe.as_handle()) {
            Ok(true) => Ok(Client::over(pipe)),
            Ok(false) | Err(_) => Err(Error::Untrusted),
        }
    }
}

impl<T: Read + Write> Client<T> {
    /// A client over an already-open byte stream.
    pub fn over(io: T) -> Self {
        Client {
            io,
            decoder: FrameDecoder::new(MAX_SERVER_FRAME),
            buf: vec![0; 64 * 1024],
        }
    }

    /// Introduces this client and learns the daemon's version and features.
    pub fn hello(&mut self) -> Result<ServerInfo, Error> {
        let request = Request::Hello {
            proto_min: PROTO_VERSION,
            proto_max: PROTO_VERSION,
            client: CLIENT_NAME.to_string(),
        };
        match self.ask(&request)? {
            Response::Hello {
                proto,
                server,
                ready,
                features,
            } => Ok(ServerInfo {
                server,
                proto,
                ready,
                features,
            }),
            other => Err(unexpected("Hello", &other)),
        }
    }

    /// The daemon's state: every volume, its phase and entry count.
    pub fn status(&mut self) -> Result<DaemonStatus, Error> {
        match self.ask(&Request::Status)? {
            Response::Status(status) => Ok(status),
            other => Err(unexpected("Status", &other)),
        }
    }

    /// Runs a search in goz's (Everything-compatible) syntax, sorted by name,
    /// with sizes and modification times. `limit` caps the rows returned;
    /// `total` in the result still counts every match. Pages are merged.
    pub fn search(&mut self, query: &str, limit: Option<u32>) -> Result<QueryResults, Error> {
        let request = Request::Query(QueryRequest {
            query: query.to_string(),
            scope: None,
            sort: SortSpec {
                key: SortKey::Name,
                dir: SortDir::Asc,
            },
            offset: 0,
            limit,
            want_size: true,
            want_mtime: true,
            match_case: false,
            want_total_size: false,
            want_ctime: false,
            want_atime: false,
            want_attrib: false,
            want_rtime: false,
        });
        self.send(&request)?;
        let mut merged: Option<QueryResults> = None;
        loop {
            let page = match self.receive()? {
                Response::Results(page) => page,
                other => return Err(unexpected("Results", &other)),
            };
            let more = page.more;
            merged = Some(match merged {
                None => page,
                Some(mut acc) => {
                    acc.items.extend(page.items);
                    acc.total = page.total;
                    acc.more = page.more;
                    acc.volumes_incomplete |= page.volumes_incomplete;
                    acc.metadata_pending |= page.metadata_pending;
                    acc.generation = page.generation;
                    acc
                }
            });
            if !more {
                return Ok(merged.expect("at least one page"));
            }
        }
    }

    fn ask(&mut self, request: &Request) -> Result<Response, Error> {
        self.send(request)?;
        self.receive()
    }

    fn send(&mut self, request: &Request) -> Result<(), Error> {
        let mut frame = Vec::new();
        encode_request(request, &mut frame);
        self.io.write_all(&frame)?;
        self.io.flush()?;
        Ok(())
    }

    /// Reads until one whole frame has arrived and decodes it. A refusal
    /// from the daemon becomes [`Error::Refused`].
    fn receive(&mut self) -> Result<Response, Error> {
        loop {
            match self.decoder.next_frame() {
                Ok(Some(frame)) => {
                    return match decode_response_frame(&frame) {
                        Ok(Response::Error { code, message }) => Err(Error::Refused {
                            code: format!("{code:?}"),
                            message,
                        }),
                        Ok(response) => Ok(response),
                        Err(e) => Err(Error::Protocol(e.to_string())),
                    };
                }
                Ok(None) => {}
                Err(e) => return Err(Error::Protocol(e.to_string())),
            }
            let n = self.io.read(&mut self.buf)?;
            if n == 0 {
                return Err(Error::Protocol("the daemon closed the connection".into()));
            }
            self.decoder.feed(&self.buf[..n]);
        }
    }
}

fn unexpected(wanted: &str, got: &Response) -> Error {
    let kind = match got {
        Response::Hello { .. } => "Hello",
        Response::Results(_) => "Results",
        Response::Status(_) => "Status",
        Response::Config(_) => "Config",
        Response::Watching => "Watching",
        Response::Changed { .. } => "Changed",
        Response::Error { .. } => "Error",
    };
    Error::Protocol(format!("expected {wanted}, got {kind}"))
}

#[cfg(test)]
mod tests;
