//! Content search off the UI thread. For each query (the newest one waiting;
//! older ones are skipped while typing) the worker sends the matching files
//! at once, then the same files again with snippets, which take longer:
//! they are cut from the files themselves, PDFs through the `is-extract`
//! worker. A newer query interrupts the snippets of an older one.
//!
//! Until the background indexer has built an index there is nothing to
//! search, and every query is answered with no files.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;

use is_content::ContentIndex;
use is_content::extract::{self, Extractor};

/// Shorter queries are not searched by content: they match too much.
pub const MIN_CHARS: usize = 3;
/// Snippet length in characters: short enough that the match, which sits
/// a third of the way in, is visible beside the file name.
const SNIPPET_CHARS: usize = 80;

/// A file whose contents match, with its snippet once it is cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    pub snippet: Option<String>,
}

pub struct Content {
    to_worker: Sender<String>,
    from_worker: Receiver<(String, Vec<Hit>)>,
}

impl Content {
    /// Starts the worker on the index in `dir` (opened when it exists).
    pub fn start(dir: Option<PathBuf>, wake: impl Fn() + Send + 'static, limit: usize) -> Content {
        let (to_worker, queries) = channel::<String>();
        let (answers, from_worker) = channel();
        thread::Builder::new()
            .name("content-search".into())
            .spawn(move || {
                let mut index: Option<ContentIndex> = None;
                let mut extractor = Extractor::default();
                let mut next = None;
                loop {
                    let Some(mut query) = next.take().or_else(|| queries.recv().ok()) else {
                        return;
                    };
                    while let Ok(newer) = queries.try_recv() {
                        query = newer;
                    }
                    if index.is_none() {
                        index = dir
                            .as_deref()
                            .and_then(|d| ContentIndex::open_existing(d).ok());
                    }
                    let hits: Vec<Hit> = index
                        .as_ref()
                        .and_then(|i| i.search(&query, limit).ok())
                        .unwrap_or_default()
                        .into_iter()
                        .map(|h| Hit {
                            path: h.path,
                            snippet: None,
                        })
                        .collect();
                    if answers.send((query.clone(), hits.clone())).is_err() {
                        return; // the window is gone
                    }
                    wake();

                    let terms = extract::snippet_terms(&query);
                    let terms: Vec<&str> = terms.iter().map(String::as_str).collect();
                    let mut with_snippets = Vec::with_capacity(hits.len());
                    for hit in hits {
                        match queries.try_recv() {
                            Ok(newer) => {
                                next = Some(newer);
                                break;
                            }
                            Err(TryRecvError::Disconnected) => return,
                            Err(TryRecvError::Empty) => {}
                        }
                        let snippet = extractor
                            .extract(Path::new(&hit.path))
                            .ok()
                            .and_then(Result::ok)
                            .and_then(|text| extract::snippet(&text, &terms, SNIPPET_CHARS));
                        with_snippets.push(Hit { snippet, ..hit });
                    }
                    if next.is_none() {
                        if answers.send((query, with_snippets)).is_err() {
                            return;
                        }
                        wake();
                    }
                }
            })
            .expect("spawning the content search thread");
        Content {
            to_worker,
            from_worker,
        }
    }

    /// Asks for files containing `query`, if it is long enough.
    pub fn request(&self, query: &str) {
        if query.trim().chars().count() >= MIN_CHARS {
            let _ = self.to_worker.send(query.to_string());
        }
    }

    /// Answers that have arrived since the last call.
    pub fn answers(&self) -> impl Iterator<Item = (String, Vec<Hit>)> + '_ {
        self.from_worker.try_iter()
    }
}
