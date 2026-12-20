//! `isd`: the filename engine service. It will run as LocalSystem, build and
//! follow each NTFS volume's index, write snapshots, and answer queries over
//! the pipe named in `is-proto` (docs/ASSESSMENT.md §4.1).

use std::process::ExitCode;

fn main() -> ExitCode {
    if !cfg!(windows) {
        eprintln!("isd: runs on Windows only");
        return ExitCode::from(2);
    }
    eprintln!(
        "isd {}: not implemented yet (Phase 2). Protocol {}, pipe {}",
        env!("CARGO_PKG_VERSION"),
        is_proto::PROTOCOL_VERSION,
        is_proto::PIPE_NAME,
    );
    ExitCode::FAILURE
}
