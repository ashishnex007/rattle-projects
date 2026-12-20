//! `is`: the command-line client. Filename search goes to goz's daemon
//! (`gozd`, docs/decisions/0001) through `is-goz`.
//!
//! Exit codes: 0 ok, 1 failure (goz unreachable or refused), 2 usage error.

use std::process::ExitCode;

const USAGE: &str = "\
usage: is search [-n N | --all] QUERY...   search file names (goz syntax)
       is status                           goz's volumes and their state
       is --version | --help

QUERY uses goz's syntax, which follows Everything's: ext:pdf, size:>1gb,
dm:2024, a|b, !draft, regex:... Shows the first 100 results unless -n or --all.";

enum Command {
    Version,
    Help,
    Search { query: String, limit: Option<u32> },
    Status,
}

fn parse(args: &[String]) -> Result<Command, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["--version" | "-V"] => Ok(Command::Version),
        ["--help" | "-h"] => Ok(Command::Help),
        ["status"] => Ok(Command::Status),
        ["search", rest @ ..] => {
            let mut limit = Some(100);
            let mut terms = Vec::new();
            let mut it = rest.iter();
            while let Some(&word) = it.next() {
                match word {
                    "-n" => {
                        let n = it.next().ok_or("-n needs a number")?;
                        limit = Some(n.parse().map_err(|_| format!("-n: not a number: {n}"))?);
                    }
                    "--all" => limit = None,
                    term => terms.push(term),
                }
            }
            if terms.is_empty() {
                return Err("search needs a query".into());
            }
            Ok(Command::Search {
                query: terms.join(" "),
                limit,
            })
        }
        [] => Err("no command".into()),
        [other, ..] => Err(format!("unknown command {other}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match parse(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("is: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match command {
        Command::Version => {
            println!(
                "is {} (protocol {})",
                env!("CARGO_PKG_VERSION"),
                is_proto::PROTOCOL_VERSION
            );
            ExitCode::SUCCESS
        }
        Command::Help => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Command::Search { query, limit } => report(goz::search(&query, limit)),
        Command::Status => report(goz::status()),
    }
}

fn report(outcome: Result<(), String>) -> ExitCode {
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("is: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
mod goz {
    use std::io::{self, BufWriter, Write};

    use is_goz::Client;

    pub fn search(query: &str, limit: Option<u32>) -> Result<(), String> {
        let mut client = Client::connect().map_err(|e| e.to_string())?;
        let results = client.search(query, limit).map_err(|e| e.to_string())?;
        let mut out = BufWriter::new(io::stdout().lock());
        for item in &results.items {
            writeln!(out, "{}", item.path).map_err(|e| e.to_string())?;
        }
        out.flush().map_err(|e| e.to_string())?;
        if results.total > results.items.len() as u64 {
            eprintln!(
                "({} of {} matches; -n N or --all for more)",
                results.items.len(),
                results.total
            );
        }
        if results.volumes_incomplete {
            eprintln!("(some volumes are still being indexed: results may be incomplete)");
        }
        Ok(())
    }

    pub fn status() -> Result<(), String> {
        let mut client = Client::connect().map_err(|e| e.to_string())?;
        let info = client.hello().map_err(|e| e.to_string())?;
        let status = client.status().map_err(|e| e.to_string())?;
        println!(
            "{} (protocol {}), {}; features: {}",
            info.server,
            info.proto,
            if info.ready {
                "ready"
            } else {
                "still indexing"
            },
            if info.features.is_empty() {
                "none".to_string()
            } else {
                info.features.join(", ")
            },
        );
        for v in &status.volumes {
            let mount = v.mounts.first().map_or(v.guid.as_str(), String::as_str);
            println!("  {mount:<8} {:>12} entries  {}", v.entries, v.phase);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod goz {
    const ONLY_WINDOWS: &str = "goz, the filename engine, runs on Windows only";

    pub fn search(_query: &str, _limit: Option<u32>) -> Result<(), String> {
        Err(ONLY_WINDOWS.into())
    }

    pub fn status() -> Result<(), String> {
        Err(ONLY_WINDOWS.into())
    }
}
