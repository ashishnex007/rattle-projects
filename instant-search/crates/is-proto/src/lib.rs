//! The wire protocol between `isd` (the service) and its clients (`is`, the
//! UI, the content indexer): message types and framing over a message-mode
//! named pipe.
//!
//! Every incompatible change bumps [`PROTOCOL_VERSION`], and with it the pipe
//! name, so an old client never talks to a new service by mistake.

/// Version of the wire protocol.
pub const PROTOCOL_VERSION: u16 = 1;

/// Name of the service's query pipe. It ends in the protocol version.
pub const PIPE_NAME: &str = r"\\.\pipe\instantsearch-v1";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_name_carries_the_protocol_version() {
        assert!(PIPE_NAME.ends_with(&format!("-v{PROTOCOL_VERSION}")));
    }
}
