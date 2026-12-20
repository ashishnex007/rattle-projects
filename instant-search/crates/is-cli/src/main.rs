//! `is`: the command-line client. It will send queries to `isd` over the
//! named pipe and print results (plain or `--json`). For now it only knows
//! `--version` and `--help`.
//!
//! Exit codes: 0 ok, 2 usage error.

use std::process::ExitCode;

const USAGE: &str = "\
usage: is [--version | --help]

Searching arrives in Phase 2, once the isd service exists.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["--version" | "-V"] => {
            println!(
                "is {} (protocol {})",
                env!("CARGO_PKG_VERSION"),
                is_proto::PROTOCOL_VERSION
            );
            ExitCode::SUCCESS
        }
        ["--help" | "-h"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
