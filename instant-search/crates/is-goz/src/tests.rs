//! The client against an in-memory `gozd`: replies are encoded with goz's own
//! encoder, and what the client sends is decoded with goz's own decoder.

use std::io::{self, Cursor, Read, Write};

use goz_core::proto::{
    FrameDecoder, MAX_CLIENT_FRAME, ProtoError, Request, Response, decode_request,
    encode_response_frame,
};

use super::*;

/// Replies prepared in advance, handed out a few bytes at a time so frames
/// arrive split across reads; everything the client writes is kept.
struct FakeDaemon {
    replies: Cursor<Vec<u8>>,
    sent: Vec<u8>,
}

impl FakeDaemon {
    fn replying(responses: &[Response]) -> Self {
        let mut bytes = Vec::new();
        for r in responses {
            encode_response_frame(r, &mut bytes);
        }
        FakeDaemon {
            replies: Cursor::new(bytes),
            sent: Vec::new(),
        }
    }

    fn requests(&self) -> Vec<Request> {
        let mut decoder = FrameDecoder::new(MAX_CLIENT_FRAME);
        decoder.feed(&self.sent);
        let mut out = Vec::new();
        while let Some(frame) = decoder.next_frame().unwrap() {
            out.push(decode_request(&frame).unwrap());
        }
        out
    }
}

impl Read for FakeDaemon {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(7);
        self.replies.read(&mut buf[..n])
    }
}

impl Write for FakeDaemon {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.sent.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn item(path: &str, size: u64) -> ResultItem {
    ResultItem {
        path: path.to_string(),
        path_u16: None,
        size: Some(size),
        mtime_ft: Some(133_000_000_000_000_000),
        is_dir: false,
        ctime_ft: None,
        atime_ft: None,
        rtime_ft: None,
        attrib: None,
    }
}

fn page(items: Vec<ResultItem>, total: u64, more: bool) -> Response {
    Response::Results(QueryResults {
        total,
        items,
        more,
        volumes_incomplete: false,
        metadata_pending: false,
        generation: 7,
        total_size: None,
    })
}

#[test]
fn hello_sends_our_name_and_reads_the_features() {
    let mut client = Client::over(FakeDaemon::replying(&[Response::Hello {
        proto: 1,
        server: "gozd 0.7.2".into(),
        ready: true,
        features: vec!["watch".into()],
    }]));
    let info = client.hello().unwrap();
    assert_eq!(
        info,
        ServerInfo {
            server: "gozd 0.7.2".into(),
            proto: 1,
            ready: true,
            features: vec!["watch".into()]
        }
    );
    let sent = client.io.requests();
    assert_eq!(sent.len(), 1);
    match &sent[0] {
        Request::Hello {
            proto_min,
            proto_max,
            client,
        } => {
            assert_eq!((*proto_min, *proto_max), (PROTO_VERSION, PROTO_VERSION));
            assert!(client.starts_with("instantsearch/"), "{client}");
        }
        _ => panic!("expected Hello"),
    }
}

#[test]
fn search_merges_every_page() {
    let mut client = Client::over(FakeDaemon::replying(&[
        page(
            vec![item(r"R:\data\a.pdf", 10), item(r"R:\data\b.pdf", 20)],
            3,
            true,
        ),
        page(vec![item(r"R:\data\c.pdf", 30)], 3, false),
    ]));
    let results = client.search("ext:pdf", None).unwrap();
    let paths: Vec<&str> = results.items.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(
        paths,
        [r"R:\data\a.pdf", r"R:\data\b.pdf", r"R:\data\c.pdf"]
    );
    assert_eq!(results.items[2].size, Some(30));
    assert_eq!(results.total, 3);
    assert!(!results.more);

    match &client.io.requests()[..] {
        [Request::Query(q)] => {
            assert_eq!(q.query, "ext:pdf");
            assert!(q.want_size && q.want_mtime);
            assert_eq!(q.limit, None);
        }
        _ => panic!("expected one Query"),
    }
}

#[test]
fn a_refusal_carries_the_daemons_reason() {
    let mut client = Client::over(FakeDaemon::replying(&[Response::Error {
        code: ProtoError::BadQuery,
        message: "unbalanced <".into(),
    }]));
    match client.search("a<b", Some(10)) {
        Err(Error::Refused { code, message }) => {
            assert_eq!(code, "BadQuery");
            assert_eq!(message, "unbalanced <");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_wrong_reply_is_a_protocol_error() {
    let mut client = Client::over(FakeDaemon::replying(&[Response::Watching]));
    assert!(matches!(client.hello(), Err(Error::Protocol(m)) if m.contains("expected Hello")));
}

#[test]
fn a_closed_connection_is_a_protocol_error() {
    let mut client = Client::over(FakeDaemon::replying(&[]));
    assert!(matches!(client.hello(), Err(Error::Protocol(m)) if m.contains("closed")));
}
