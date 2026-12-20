//! `iscontent`: the background content indexer.
//!
//! Keeps the content index current while the user works: a full refresh at
//! start, then it watches the indexed folders and re-reads only the files
//! that changed, once changes have been quiet for a moment. A folder change,
//! a watcher overflow, a change to the folder list (`is content add`), or
//! six hours passing trigger a full refresh instead.
//!
//! Runs as the user at background priority (Windows: idle CPU priority and
//! background mode, which also lowers disk priority). One copy runs per
//! index folder and session; a second start exits at once.
//!
//! `IS_CONTENT_DIR` overrides the index folder. Progress goes to
//! `indexer.log` in that folder.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use is_content::ContentIndex;
use is_content::extract::Extractor;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

/// Changes are applied once none have arrived for this long...
const QUIET: Duration = Duration::from_secs(2);
/// ...or once the oldest waiting change is this old, whatever keeps changing.
const MAX_WAIT: Duration = Duration::from_secs(10);
/// A full refresh at least this often catches anything the watcher missed.
const FULL_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// After a failed update or refresh, wait this long before trying again.
const RETRY: Duration = Duration::from_secs(3);
/// Failed small updates in a row before falling back to a full refresh.
const MAX_FAILURES: u32 = 5;
/// The log is started afresh beyond this size (the old one kept as .old).
const MAX_LOG_BYTES: u64 = 1024 * 1024;

fn main() -> ExitCode {
    let Some(dir) = std::env::var_os("IS_CONTENT_DIR")
        .map(PathBuf::from)
        .or_else(is_content::default_dir)
    else {
        eprintln!("iscontent: cannot tell where the content index is (no LOCALAPPDATA or HOME)");
        return ExitCode::FAILURE;
    };
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("iscontent: {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    let log = Log::open(&dir.join("indexer.log"));

    // One copy per index folder and session. The claim is held until main
    // returns (its handles close when the process exits).
    #[cfg(windows)]
    let _instance = {
        use is_winfs::instance::{Acquire, Instance};
        let name = format!("InstantSearch-content-{:016x}", fnv(&dir.to_string_lossy()));
        match Instance::acquire(&name) {
            Ok(Acquire::First(instance)) => Some(instance),
            Ok(Acquire::AlreadyRunning) => return ExitCode::SUCCESS,
            Err(e) => {
                log.line(&format!(
                    "single-instance check failed, running anyway: {e}"
                ));
                None
            }
        }
    };
    #[cfg(windows)]
    if let Err(e) = is_winfs::process::run_in_background() {
        log.line(&format!("could not lower priority: {e}"));
    }

    match run(&dir, &log) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log.line(&format!("stopped: {e}"));
            ExitCode::FAILURE
        }
    }
}

fn run(dir: &Path, log: &Log) -> std::io::Result<()> {
    let index = ContentIndex::open(dir)?;
    let mut extractor = Extractor::default();
    let roots_file = dir.join("roots.txt");
    log.line(&format!("started; index in {}", dir.display()));

    let (mut watcher, mut events) = watch(dir, &index.roots()?, log)?;
    let mut rescan = !full(&index, &mut extractor, log);
    let mut last_full = Instant::now();

    let mut pending: HashSet<PathBuf> = HashSet::new();
    let mut oldest: Option<Instant> = None;
    let mut roots_changed = false;
    // After a failure, nothing is retried before this (and failures in a row
    // are counted, to give up on small updates and walk everything instead).
    let mut not_before = Instant::now();
    let mut failures = 0u32;
    loop {
        match events.recv_timeout(QUIET) {
            Ok(Ok(event)) => {
                rescan |= event.need_rescan();
                for path in event.paths {
                    if path == roots_file {
                        roots_changed = true;
                    } else if !path.starts_with(dir) {
                        pending.insert(path);
                    }
                }
                let first = *oldest.get_or_insert_with(Instant::now);
                if first.elapsed() < MAX_WAIT {
                    continue; // keep gathering while changes keep coming
                }
            }
            Ok(Err(e)) => {
                // Usually the watcher's buffer overflowing on a burst: some
                // changes are lost, so only a walk can be trusted.
                log.line(&format!("watcher: {e}; will refresh everything"));
                rescan = true;
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(std::io::Error::other("the folder watcher stopped"));
            }
        }

        if roots_changed {
            roots_changed = false;
            let roots = index.roots()?;
            log.line(&format!("folder list changed: {} folders", roots.len()));
            drop(watcher);
            (watcher, events) = watch(dir, &roots, log)?;
            rescan = true;
        }
        if Instant::now() < not_before {
            continue; // waiting after a failure
        }
        if rescan || last_full.elapsed() >= FULL_EVERY {
            pending.clear();
            oldest = None;
            last_full = Instant::now();
            rescan = !full(&index, &mut extractor, log);
            if rescan {
                not_before = Instant::now() + RETRY;
            }
        } else if !pending.is_empty() {
            let paths: Vec<PathBuf> = pending.drain().collect();
            oldest = None;
            let started = Instant::now();
            match index.update_paths(&mut extractor, &paths) {
                Ok(u) => {
                    failures = 0;
                    if u.needs_full {
                        log.line("a folder changed; refreshing everything");
                        rescan = true;
                        continue;
                    }
                    let r = u.refresh;
                    if r.added + r.updated + r.removed > 0 {
                        log.line(&format!(
                            "{} changed paths: {} added, {} updated, {} removed in {} ms",
                            paths.len(),
                            r.added,
                            r.updated,
                            r.removed,
                            started.elapsed().as_millis()
                        ));
                    }
                }
                Err(e) => {
                    // Often brief (a scanner holding a fresh index file):
                    // keep the paths and try again shortly; after repeated
                    // failures, walk everything instead of losing changes.
                    failures += 1;
                    pending.extend(paths);
                    not_before = Instant::now() + RETRY;
                    if failures >= MAX_FAILURES {
                        log.line(&format!(
                            "update failed {failures} times ({e}); will refresh everything"
                        ));
                        failures = 0;
                        rescan = true;
                    } else {
                        log.line(&format!(
                            "update failed ({e}); retrying in {} s",
                            RETRY.as_secs()
                        ));
                    }
                }
            }
        }
    }
}

/// A watcher on every root (recursive) and on the index folder itself, for
/// changes to the folder list.
fn watch(
    dir: &Path,
    roots: &[PathBuf],
    log: &Log,
) -> std::io::Result<(RecommendedWatcher, Receiver<notify::Result<notify::Event>>)> {
    let (send, events) = channel();
    let mut watcher = notify::recommended_watcher(send).map_err(std::io::Error::other)?;
    watcher
        .watch(dir, RecursiveMode::NonRecursive)
        .map_err(std::io::Error::other)?;
    for root in roots {
        if let Err(e) = watcher.watch(root, RecursiveMode::Recursive) {
            log.line(&format!("cannot watch {}: {e}", root.display()));
        }
    }
    Ok((watcher, events))
}

/// A full refresh; false if it failed (to be retried).
fn full(index: &ContentIndex, extractor: &mut Extractor, log: &Log) -> bool {
    let started = Instant::now();
    match index.refresh_using(extractor) {
        Ok(r) => {
            log.line(&format!(
            "full refresh: {} added, {} updated, {} unchanged, {} removed, {} without text, {} unreadable in {:.1} s",
            r.added,
            r.updated,
            r.unchanged,
            r.removed,
            r.skipped,
            r.failed.len(),
            started.elapsed().as_secs_f64()
            ));
            true
        }
        Err(e) => {
            log.line(&format!(
                "full refresh failed ({e}); retrying in {} s",
                RETRY.as_secs()
            ));
            false
        }
    }
}

/// A small append-only log; failures to write it are ignored.
struct Log(PathBuf);

impl Log {
    fn open(path: &Path) -> Log {
        if fs::metadata(path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
            let _ = fs::rename(path, path.with_extension("log.old"));
        }
        Log(path.to_path_buf())
    }

    fn line(&self, text: &str) {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.0) {
            let _ = writeln!(f, "{secs} {text}");
        }
    }
}

/// FNV-1a, to give each index folder its own single-instance name.
#[cfg(windows)]
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}
