//! `isbench`: benchmark tooling for InstantSearch (docs/ASSESSMENT.md §7).
//!
//! `isbench gen` plans a synthetic dataset from a seed, writes its manifest
//! (the ground truth), and creates it on disk.
//!
//! Exit codes: 0 ok, 1 failure, 2 usage error.

mod model;
mod rng;
mod write;

use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::process::ExitCode;

use model::Dataset;

const USAGE: &str = "\
usage: isbench gen --files N --seed S --manifest FILE [--out DIR] [--threads T]

  --files N        number of files (about N/10 folders are added)
  --seed S         dataset seed; the same seed gives the same dataset
  --manifest FILE  where to write the manifest (keep it outside --out)
  --out DIR        create the dataset here; must not exist or be empty.
                   Without it, only the manifest is written.
  --threads T      writer threads (default: available cores)";

struct GenArgs {
    files: usize,
    seed: u64,
    manifest: PathBuf,
    out: Option<PathBuf>,
    threads: usize,
}

fn parse_gen(args: &[String]) -> Result<GenArgs, String> {
    let mut files = None;
    let mut seed = None;
    let mut manifest = None;
    let mut out = None;
    let mut threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--files" => files = Some(value()?.parse().map_err(|e| format!("--files: {e}"))?),
            "--seed" => seed = Some(value()?.parse().map_err(|e| format!("--seed: {e}"))?),
            "--manifest" => manifest = Some(PathBuf::from(value()?)),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--threads" => threads = value()?.parse().map_err(|e| format!("--threads: {e}"))?,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(GenArgs {
        files: files.ok_or("--files is required")?,
        seed: seed.ok_or("--seed is required")?,
        manifest: manifest.ok_or("--manifest is required")?,
        out,
        threads,
    })
}

fn run_gen(a: GenArgs) -> Result<(), String> {
    let ds = Dataset::plan(a.files, a.seed);
    let file = File::create(&a.manifest).map_err(|e| format!("{}: {e}", a.manifest.display()))?;
    ds.write_manifest(BufWriter::new(file))
        .map_err(|e| format!("manifest: {e}"))?;
    let logical: u64 = ds.entries.iter().map(|e| e.size).sum();
    eprintln!(
        "planned {} files, {} folders, {} distinct file names ({:.1}%), {:.1} GiB logical; manifest {}",
        ds.files,
        ds.dirs,
        ds.distinct_file_names(),
        100.0 * ds.distinct_file_names() as f64 / ds.files.max(1) as f64,
        logical as f64 / f64::from(1u32 << 30),
        a.manifest.display(),
    );
    if let Some(out) = a.out {
        let elapsed =
            write::write(&ds, &out, a.threads).map_err(|e| format!("{}: {e}", out.display()))?;
        eprintln!(
            "wrote {} entries to {} in {:.1} s ({:.0} entries/s, {} threads)",
            ds.entries.len(),
            out.display(),
            elapsed.as_secs_f64(),
            ds.entries.len() as f64 / elapsed.as_secs_f64(),
            a.threads,
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("gen") => match parse_gen(&args[1..]) {
            Ok(a) => match run_gen(a) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("isbench: {e}");
                    ExitCode::FAILURE
                }
            },
            Err(e) => {
                eprintln!("isbench: {e}\n\n{USAGE}");
                ExitCode::from(2)
            }
        },
        Some("--help" | "-h") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
