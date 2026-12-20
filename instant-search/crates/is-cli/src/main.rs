//! `is`: the command-line client.
//!
//! - `find` / `open`: apps and Windows settings (`is-providers`), plus files.
//! - `search` / `status`: files only, from goz's daemon (`gozd`,
//!   docs/decisions/0001) through `is-goz`.
//! - `content ...`: words inside documents (`is-content`).
//!
//! Exit codes: 0 ok, 1 failure (nothing to open, goz unreachable or
//! refused), 2 usage error.

mod content;

use std::process::ExitCode;

use is_providers::{Item, Kind};

const USAGE: &str = "\
usage: is find [-n N] QUERY...             apps, settings and files
       is open QUERY...                    open the best app or settings page
       is search [-n N | --all] QUERY...   files only (goz syntax)
       is status                           goz's volumes and their state
       is content add FOLDER               index the text of files in FOLDER
       is content refresh                  pick up changed, new and deleted files
       is content search [-n N] WORDS...   files containing all the words
       is content status                   indexed folders and file count
       is --version | --help

find and open match names the way a launcher does: 'vsc' finds Visual
Studio Code, 'dark mode' finds Colors. search uses goz's syntax, which
follows Everything's: ext:pdf, size:>1gb, dm:2024, a|b, !draft, regex:...";

enum Command {
    Version,
    Help,
    Find { query: String, limit: usize },
    Open { query: String },
    Search { query: String, limit: Option<u32> },
    Status,
    ContentAdd { folder: String },
    ContentRefresh,
    ContentSearch { query: String, limit: usize },
    ContentStatus,
}

/// Splits `-n N` / `--all` from the query words.
fn options(rest: &[&str], default: Option<u32>) -> Result<(String, Option<u32>), String> {
    let mut limit = default;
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
        return Err("a query is needed".into());
    }
    Ok((terms.join(" "), limit))
}

fn parse(args: &[String]) -> Result<Command, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["--version" | "-V"] => Ok(Command::Version),
        ["--help" | "-h"] => Ok(Command::Help),
        ["status"] => Ok(Command::Status),
        ["search", rest @ ..] => {
            let (query, limit) = options(rest, Some(100))?;
            Ok(Command::Search { query, limit })
        }
        ["find", rest @ ..] => {
            let (query, limit) = options(rest, Some(8))?;
            Ok(Command::Find {
                query,
                limit: limit.unwrap_or(u32::MAX) as usize,
            })
        }
        ["open", rest @ ..] => {
            let (query, _) = options(rest, None)?;
            Ok(Command::Open { query })
        }
        ["content", "add", folder] => Ok(Command::ContentAdd {
            folder: folder.to_string(),
        }),
        ["content", "refresh"] => Ok(Command::ContentRefresh),
        ["content", "status"] => Ok(Command::ContentStatus),
        ["content", "search", rest @ ..] => {
            let (query, limit) = options(rest, Some(20))?;
            Ok(Command::ContentSearch {
                query,
                limit: limit.unwrap_or(u32::MAX) as usize,
            })
        }
        ["content", ..] => Err("content needs add FOLDER, refresh, search WORDS or status".into()),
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
        Command::Find { query, limit } => report(find(&query, limit)),
        Command::Open { query } => report(open(&query)),
        Command::Search { query, limit } => report(goz::search(&query, limit)),
        Command::Status => report(goz::status()),
        Command::ContentAdd { folder } => report(content::add(&folder)),
        Command::ContentRefresh => report(content::refresh()),
        Command::ContentSearch { query, limit } => report(content::search(&query, limit)),
        Command::ContentStatus => report(content::status()),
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

/// Every installed app and settings page.
fn candidates() -> Result<Vec<Item>, String> {
    let mut items = is_providers::apps().map_err(|e| format!("listing apps: {e}"))?;
    items.extend(is_providers::settings());
    Ok(items)
}

fn label(item: &Item) -> &'static str {
    match item.kind {
        Kind::App => "app",
        Kind::Setting => "setting",
    }
}

fn find(query: &str, limit: usize) -> Result<(), String> {
    let items = candidates()?;
    for (_, item) in is_providers::rank(query, &items, limit) {
        if item.detail.is_empty() {
            println!("{:<8} {}", label(item), item.name);
        } else {
            println!("{:<8} {}  ({})", label(item), item.name, item.detail);
        }
    }
    match goz::files(query, limit as u32) {
        Ok(paths) => paths.iter().for_each(|p| println!("{:<8} {p}", "file")),
        Err(e) => eprintln!("(no files: {e})"),
    }
    Ok(())
}

fn open(query: &str) -> Result<(), String> {
    let items = candidates()?;
    let (_, best) = *is_providers::rank(query, &items, 1)
        .first()
        .ok_or_else(|| format!("no app or settings page matches '{query}'"))?;
    println!("opening {} {}", label(best), best.name);
    is_providers::open(best).map_err(|e| format!("opening {}: {e}", best.name))
}

#[cfg(windows)]
mod goz {
    use std::io::{self, BufWriter, Write};

    use is_goz::Client;

    /// The first `limit` file paths matching the query (goz syntax: every
    /// word must match), sorted by name.
    pub fn files(query: &str, limit: u32) -> Result<Vec<String>, String> {
        let mut client = Client::connect().map_err(|e| e.to_string())?;
        let results = client
            .search(query, Some(limit))
            .map_err(|e| e.to_string())?;
        Ok(results.items.into_iter().map(|i| i.path).collect())
    }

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

    pub fn files(_query: &str, _limit: u32) -> Result<Vec<String>, String> {
        Err(ONLY_WINDOWS.into())
    }

    pub fn search(_query: &str, _limit: Option<u32>) -> Result<(), String> {
        Err(ONLY_WINDOWS.into())
    }

    pub fn status() -> Result<(), String> {
        Err(ONLY_WINDOWS.into())
    }
}
