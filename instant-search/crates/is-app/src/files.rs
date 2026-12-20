//! File search off the UI thread. The window sends every query; this worker
//! answers only the newest one waiting (older ones are skipped while typing),
//! keeps its goz connection open between queries, and reconnects after an
//! error. Each answer wakes the window to repaint.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

/// Paths and "is a folder", or why goz could not answer.
pub type Answer = Result<Vec<(String, bool)>, String>;

pub struct Files {
    to_worker: Sender<String>,
    from_worker: Receiver<(String, Answer)>,
}

impl Files {
    pub fn start(wake: impl Fn() + Send + 'static, limit: u32) -> Files {
        let (to_worker, queries) = channel::<String>();
        let (answers, from_worker) = channel();
        thread::Builder::new()
            .name("goz-files".into())
            .spawn(move || {
                let mut goz = Goz::new();
                while let Ok(mut query) = queries.recv() {
                    // Skip to the newest query typed so far.
                    while let Ok(newer) = queries.try_recv() {
                        query = newer;
                    }
                    let answer = goz.search(&query, limit);
                    if answers.send((query, answer)).is_err() {
                        return; // the window is gone
                    }
                    wake();
                }
            })
            .expect("spawning the file search thread");
        Files {
            to_worker,
            from_worker,
        }
    }

    pub fn request(&self, query: &str) {
        if !query.trim().is_empty() {
            let _ = self.to_worker.send(query.to_string());
        }
    }

    /// Answers that have arrived since the last call.
    pub fn answers(&self) -> impl Iterator<Item = (String, Answer)> + '_ {
        self.from_worker.try_iter()
    }
}

#[cfg(windows)]
struct Goz {
    client: Option<is_goz::Client<std::fs::File>>,
}

#[cfg(windows)]
impl Goz {
    fn new() -> Goz {
        Goz { client: None }
    }

    fn search(&mut self, query: &str, limit: u32) -> Answer {
        if self.client.is_none() {
            self.client = Some(is_goz::Client::connect().map_err(|e| e.to_string())?);
        }
        let client = self.client.as_mut().expect("connected above");
        match client.search(query, Some(limit)) {
            Ok(results) => Ok(results
                .items
                .into_iter()
                .map(|i| (i.path, i.is_dir))
                .collect()),
            // A query goz refuses (bad syntax while typing) leaves the
            // connection usable; anything else drops it for a fresh one.
            Err(is_goz::Error::Refused { message, .. }) => Err(message),
            Err(e) => {
                self.client = None;
                Err(e.to_string())
            }
        }
    }
}

#[cfg(not(windows))]
struct Goz;

#[cfg(not(windows))]
impl Goz {
    fn new() -> Goz {
        Goz
    }

    fn search(&mut self, _query: &str, _limit: u32) -> Answer {
        Err("file search needs goz, which runs on Windows only".into())
    }
}
