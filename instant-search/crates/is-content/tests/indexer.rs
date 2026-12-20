//! The background indexer end to end: the real `iscontent` process on a
//! temporary index, kept current as files and folders change.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use is_content::ContentIndex;

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Scratch {
        let p =
            std::env::temp_dir().join(format!("is-content-indexer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Scratch(p)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The indexer process, stopped when the test ends (pass or fail).
struct Indexer(Child);
impl Drop for Indexer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(store: &Path) -> Indexer {
    Indexer(
        Command::new(env!("CARGO_BIN_EXE_iscontent"))
            .env("IS_CONTENT_DIR", store)
            .env("IS_EXTRACT_EXE", env!("CARGO_BIN_EXE_is-extract"))
            .spawn()
            .unwrap(),
    )
}

/// Waits until searching `word` finds exactly `expected` files (by name).
/// Opens the index afresh each time, as a separate reader process would.
fn wait_for(store: &Path, word: &str, expected: &[&str]) -> Duration {
    let started = Instant::now();
    let mut last = Vec::new();
    while started.elapsed() < Duration::from_secs(30) {
        if let Ok(idx) = ContentIndex::open(store)
            && let Ok(hits) = idx.search(word, 10)
        {
            last = hits
                .iter()
                .map(|h| {
                    Path::new(&h.path)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            last.sort();
            if last == expected {
                return started.elapsed();
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("searching {word:?} still finds {last:?}, expected {expected:?}");
}

#[test]
fn the_indexer_follows_files_and_folders() {
    let store = Scratch::new("store");
    let data = Scratch::new("data");
    let more = Scratch::new("more");
    fs::write(data.0.join("alpha.txt"), "alpha words").unwrap();
    let idx = ContentIndex::open(&store.0).unwrap();
    let root = idx.add_root(&data.0).unwrap();
    drop(idx);

    let _indexer = start(&store.0);
    wait_for(&store.0, "alpha", &["alpha.txt"]);

    fs::write(root.join("beta.md"), "beta words").unwrap();
    let took = wait_for(&store.0, "beta", &["beta.md"]);
    eprintln!("a new file was searchable after {took:?}");

    fs::remove_file(root.join("alpha.txt")).unwrap();
    wait_for(&store.0, "alpha", &[]);

    // A folder added to the list while the indexer runs (as `is content add`).
    fs::write(more.0.join("gamma.txt"), "gamma words").unwrap();
    ContentIndex::open(&store.0)
        .unwrap()
        .add_root(&more.0)
        .unwrap();
    wait_for(&store.0, "gamma", &["gamma.txt"]);

    // The log says what happened.
    let log = fs::read_to_string(store.0.join("indexer.log")).unwrap();
    assert!(
        log.contains("full refresh") && log.contains("folder list changed"),
        "{log}"
    );
}

#[cfg(windows)]
#[test]
fn a_second_indexer_for_the_same_index_exits_at_once() {
    let store = Scratch::new("single");
    let _first = start(&store.0);
    std::thread::sleep(Duration::from_millis(500));
    let started = Instant::now();
    let mut second = start(&store.0);
    let status = loop {
        if let Some(status) = second.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the second indexer kept running"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success());
}
