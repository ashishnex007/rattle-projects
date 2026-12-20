//! The content index: one Tantivy document per file, keyed by path, holding
//! the file's words (not its text) plus its size and modification time so a
//! refresh can skip files that did not change.
//!
//! The roots (folders the user chose) are kept in `roots.txt` beside the
//! index. A refresh walks each root, re-reads only new or changed files, and
//! drops files that are gone.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use tantivy::collector::TopDocs;
use tantivy::directory::MmapDirectory;
use tantivy::query::{QueryParser, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, STORED, STRING, Schema, TEXT, Value};
use tantivy::{Index, IndexReader, IndexWriter, TantivyDocument, Term, doc};

use crate::extract::{self, Extractor, Skip};

/// Writer memory budget: Tantivy's minimum per thread is 15 MB; one thread
/// keeps indexing gentle on the machine.
const WRITER_HEAP: usize = 30 * 1024 * 1024;

/// Folders never worth indexing by content.
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
    ".cache",
    "$Recycle.Bin",
];

pub struct ContentIndex {
    dir: PathBuf,
    index: Index,
    reader: IndexReader,
    path: Field,
    body: Field,
    mtime: Field,
    size: Field,
}

/// What one refresh did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Refresh {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub removed: usize,
    /// Supported files that gave no text (binary, too large, unreadable).
    pub skipped: usize,
    /// Documents a parser could not read (damaged, encrypted, timed out),
    /// with why. Counted in `skipped` too.
    pub unreadable: Vec<(PathBuf, String)>,
    /// Files that could not be read (locked, no permission), with why.
    pub failed: Vec<(PathBuf, String)>,
}

/// What [`ContentIndex::update_paths`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Update {
    pub refresh: Refresh,
    /// A folder changed: only a full [`ContentIndex::refresh`] can tell what.
    pub needs_full: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub score: f32,
}

fn schema() -> (Schema, [Field; 4]) {
    let mut b = Schema::builder();
    let path = b.add_text_field("path", STRING | STORED);
    let body = b.add_text_field("body", TEXT);
    let mtime = b.add_u64_field("mtime", STORED);
    let size = b.add_u64_field("size", STORED);
    (b.build(), [path, body, mtime, size])
}

/// A Tantivy error, saying which step of indexing it came from.
fn step(what: &str, e: tantivy::TantivyError) -> io::Error {
    io::Error::other(format!("{what}: {e}"))
}

fn tantivy_err(e: tantivy::TantivyError) -> io::Error {
    io::Error::other(e.to_string())
}

impl ContentIndex {
    /// Opens the index in `dir`, creating it if needed. For writers: adding
    /// folders, refreshing, the background indexer.
    pub fn open(dir: &Path) -> io::Result<ContentIndex> {
        fs::create_dir_all(dir.join("index"))?;
        Self::open_with(dir, true)
    }

    /// Opens an index that must already exist, never creating one. For
    /// readers, so a reader can never start a new empty index where one is
    /// being written. `NotFound` when there is no index yet.
    pub fn open_existing(dir: &Path) -> io::Result<ContentIndex> {
        if !dir.join("index").join("meta.json").is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no content index yet",
            ));
        }
        Self::open_with(dir, false)
    }

    fn open_with(dir: &Path, create: bool) -> io::Result<ContentIndex> {
        let (schema, [path, body, mtime, size]) = schema();
        let directory =
            MmapDirectory::open(dir.join("index")).map_err(|e| io::Error::other(e.to_string()))?;
        let index = if create {
            Index::open_or_create(directory, schema).map_err(tantivy_err)?
        } else {
            Index::open(directory).map_err(tantivy_err)?
        };
        let reader = index.reader().map_err(tantivy_err)?;
        Ok(ContentIndex {
            dir: dir.to_path_buf(),
            index,
            reader,
            path,
            body,
            mtime,
            size,
        })
    }

    /// The folders being indexed.
    pub fn roots(&self) -> io::Result<Vec<PathBuf>> {
        match fs::read_to_string(self.dir.join("roots.txt")) {
            Ok(text) => Ok(text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(PathBuf::from)
                .collect()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// Adds a folder to the roots (not yet indexed: call [`Self::refresh`]).
    pub fn add_root(&self, folder: &Path) -> io::Result<PathBuf> {
        let folder = plain_path(fs::canonicalize(folder)?);
        if !folder.is_dir() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a folder"));
        }
        let mut roots = self.roots()?;
        if !roots.contains(&folder) {
            roots.push(folder.clone());
            let text: String = roots.iter().map(|r| format!("{}\n", r.display())).collect();
            fs::write(self.dir.join("roots.txt"), text)?;
        }
        Ok(folder)
    }

    /// Number of files in the index.
    pub fn len(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Brings the index in line with the roots on disk.
    pub fn refresh(&self) -> io::Result<Refresh> {
        self.refresh_using(&mut Extractor::default())
    }

    /// [`Self::refresh`] with a given extractor (its PDF worker setup).
    pub fn refresh_using(&self, extractor: &mut Extractor) -> io::Result<Refresh> {
        let mut known = self.known()?;
        let mut writer: IndexWriter = self
            .index
            .writer_with_num_threads(1, WRITER_HEAP)
            .map_err(|e| step("opening the index writer", e))?;
        let mut report = Refresh::default();
        for root in self.roots()? {
            let mut files = Vec::new();
            walk(&root, &mut files, &mut report.failed);
            for file in files {
                let previous = known.remove(file.to_string_lossy().as_ref());
                self.index_file(&mut writer, extractor, file, previous, &mut report)?;
            }
        }
        // Whatever is left in `known` was not seen on this walk: gone.
        for gone in known.keys() {
            writer.delete_term(Term::from_field_text(self.path, gone));
            report.removed += 1;
        }
        writer.commit().map_err(|e| step("committing", e))?;
        self.reader.reload().map_err(tantivy_err)?;
        Ok(report)
    }

    /// Brings just these paths up to date: what a folder watcher reports.
    /// Files are added, re-read or removed; anything else (a folder created,
    /// renamed or deleted, a path that might have been one) sets
    /// [`Update::needs_full`], since only a walk can tell what it held.
    pub fn update_paths(&self, extractor: &mut Extractor, paths: &[PathBuf]) -> io::Result<Update> {
        let roots = self.roots()?;
        let mut writer: IndexWriter = self
            .index
            .writer_with_num_threads(1, WRITER_HEAP)
            .map_err(|e| step("opening the index writer", e))?;
        let mut update = Update::default();
        for path in paths {
            if !watched(&roots, path) {
                continue;
            }
            let previous = self.stamp_of(path)?;
            match fs::symlink_metadata(path) {
                Ok(meta) if meta.is_file() => {
                    if wanted_file(path) {
                        self.index_file(
                            &mut writer,
                            extractor,
                            path.clone(),
                            previous,
                            &mut update.refresh,
                        )?;
                    }
                }
                Ok(meta) if meta.is_dir() => update.needs_full = true,
                Ok(_) => {} // a link: not followed, as in a walk
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if previous.is_some() {
                        writer
                            .delete_term(Term::from_field_text(self.path, &path.to_string_lossy()));
                        update.refresh.removed += 1;
                    } else if !extract::supported(path) {
                        // Not a file we knew: possibly a folder that held some.
                        update.needs_full = true;
                    }
                }
                Err(e) => update.refresh.failed.push((path.clone(), e.to_string())),
            }
        }
        writer.commit().map_err(|e| step("committing", e))?;
        self.reader.reload().map_err(tantivy_err)?;
        Ok(update)
    }

    /// Reads one file into the index unless its stamp matches `previous`.
    fn index_file(
        &self,
        writer: &mut IndexWriter,
        extractor: &mut Extractor,
        file: PathBuf,
        previous: Option<(u64, u64)>,
        report: &mut Refresh,
    ) -> io::Result<()> {
        let key = file.to_string_lossy().into_owned();
        let meta = match fs::metadata(&file) {
            Ok(m) => m,
            Err(e) => {
                report.failed.push((file, e.to_string()));
                return Ok(());
            }
        };
        let stamp = (mtime_of(&meta), meta.len());
        if previous == Some(stamp) {
            report.unchanged += 1;
            return Ok(());
        }
        let (text, skipped) = match extractor.extract(&file) {
            Ok(Ok(text)) => (text, false),
            // Recorded with no words, so an unchanged file is not read again
            // on every refresh (a PDF that hangs would cost the full timeout
            // each time).
            Ok(Err(skip)) => {
                if let Skip::Unreadable(why) = skip {
                    report.unreadable.push((file.clone(), why));
                }
                (String::new(), true)
            }
            Err(e) => {
                report.failed.push((file, e.to_string()));
                return Ok(());
            }
        };
        if previous.is_some() {
            writer.delete_term(Term::from_field_text(self.path, &key));
        }
        writer
            .add_document(doc!(self.path => key, self.body => text, self.mtime => stamp.0, self.size => stamp.1))
            .map_err(tantivy_err)?;
        match (skipped, previous.is_some()) {
            (true, _) => report.skipped += 1,
            (false, true) => report.updated += 1,
            (false, false) => report.added += 1,
        }
        Ok(())
    }

    /// The (mtime, size) stored for one path, if it is in the index.
    fn stamp_of(&self, path: &Path) -> io::Result<Option<(u64, u64)>> {
        let searcher = self.reader.searcher();
        let term = Term::from_field_text(self.path, &path.to_string_lossy());
        let query = TermQuery::new(term, IndexRecordOption::Basic);
        let top = searcher
            .search(&query, &TopDocs::with_limit(1).order_by_score())
            .map_err(tantivy_err)?;
        let Some((_, address)) = top.first() else {
            return Ok(None);
        };
        let doc: TantivyDocument = searcher.doc(*address).map_err(tantivy_err)?;
        let num = |f: Field| doc.get_first(f).and_then(|v| v.as_u64()).unwrap_or(0);
        Ok(Some((num(self.mtime), num(self.size))))
    }

    /// Every indexed path with its (mtime, size) at indexing time.
    fn known(&self) -> io::Result<HashMap<String, (u64, u64)>> {
        self.reader.reload().map_err(tantivy_err)?;
        let searcher = self.reader.searcher();
        let mut known = HashMap::new();
        for segment in searcher.segment_readers() {
            let store = segment.get_store_reader(64)?;
            for id in segment.doc_ids_alive() {
                let doc: TantivyDocument = store.get(id).map_err(tantivy_err)?;
                let text = |f: Field| doc.get_first(f).and_then(|v| v.as_str()).map(str::to_owned);
                let num = |f: Field| doc.get_first(f).and_then(|v| v.as_u64()).unwrap_or(0);
                if let Some(path) = text(self.path) {
                    known.insert(path, (num(self.mtime), num(self.size)));
                }
            }
        }
        Ok(known)
    }

    /// Files whose words match `query` (words, "phrases", AND/OR, -not),
    /// best first.
    pub fn search(&self, query: &str, limit: usize) -> io::Result<Vec<Hit>> {
        let searcher = self.reader.searcher();
        let mut parser = QueryParser::for_index(&self.index, vec![self.body]);
        parser.set_conjunction_by_default();
        let (query, _errors) = parser.parse_query_lenient(query);
        let top = searcher
            .search(&query, &TopDocs::with_limit(limit).order_by_score())
            .map_err(tantivy_err)?;
        top.into_iter()
            .map(|(score, address)| {
                let doc: TantivyDocument = searcher.doc(address).map_err(tantivy_err)?;
                let path = doc
                    .get_first(self.path)
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                Ok(Hit { path, score })
            })
            .collect()
    }
}

/// Windows' canonical form (`\\?\C:\x`, `\\?\UNC\server\share`) back to the
/// ordinary one people read and other programs accept (`C:\x`,
/// `\\server\share`). Other paths are returned unchanged.
fn plain_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\")
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(rest);
    }
    path
}

fn mtime_of(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// Whether `path` is under one of `roots` and not inside a skipped folder
/// (`node_modules` and the like churn constantly during builds).
fn watched(roots: &[PathBuf], path: &Path) -> bool {
    let Some(root) = roots.iter().find(|r| path.starts_with(r)) else {
        return false;
    };
    let inside = path.strip_prefix(root).unwrap_or(path);
    !inside.components().any(|c| {
        SKIP_DIRS
            .iter()
            .any(|s| c.as_os_str().eq_ignore_ascii_case(s))
    })
}

/// A file the index reads: a supported type, and not one of Office's lock
/// files ("~$report.docx") that exist while a document is open.
fn wanted_file(path: &Path) -> bool {
    extract::supported(path)
        && !path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("~$"))
}

/// Supported files under `dir`, skipping junk folders and not following
/// links (junctions and symlinks can loop).
fn walk(dir: &Path, files: &mut Vec<PathBuf>, failed: &mut Vec<(PathBuf, String)>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            failed.push((dir.to_path_buf(), e.to_string()));
            return;
        }
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            let name = entry.file_name();
            if !SKIP_DIRS.iter().any(|s| name.eq_ignore_ascii_case(s)) {
                walk(&path, files, failed);
            }
        } else if kind.is_file() && wanted_file(&path) {
            files.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("is-content-{name}-{}", std::process::id()));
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

    fn names(hits: &[Hit]) -> Vec<String> {
        let mut n: Vec<String> = hits
            .iter()
            .map(|h| {
                Path::new(&h.path)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        n.sort();
        n
    }

    /// Sets a file's modification time, so a change is seen even within
    /// the one-second resolution the index keeps.
    fn touch(path: &Path, secs: u64) {
        let f = fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn index_search_update_and_remove() {
        let data = Scratch::new("data");
        let store = Scratch::new("store");
        fs::create_dir_all(data.0.join("notes")).unwrap();
        fs::create_dir_all(data.0.join("node_modules")).unwrap();
        fs::write(
            data.0.join("notes/invoice.md"),
            "Invoice 4711 for the quarterly audit",
        )
        .unwrap();
        fs::write(data.0.join("notes/plan.txt"), "Plan the audit with finance").unwrap();
        fs::write(data.0.join("photo.jpg"), "not text").unwrap();
        fs::write(data.0.join("~$lock.txt"), "audit lock file").unwrap();
        fs::write(data.0.join("node_modules/dep.js"), "audit everything").unwrap();

        let idx = ContentIndex::open(&store.0).unwrap();
        idx.add_root(&data.0).unwrap();
        let r = idx.refresh().unwrap();
        assert_eq!(
            (r.added, r.updated, r.unchanged, r.removed),
            (2, 0, 0, 0),
            "{r:?}"
        );
        assert_eq!(
            names(&idx.search("audit", 10).unwrap()),
            ["invoice.md", "plan.txt"]
        );
        assert_eq!(
            names(&idx.search("audit finance", 10).unwrap()),
            ["plan.txt"],
            "words are ANDed"
        );
        assert_eq!(names(&idx.search("4711", 10).unwrap()), ["invoice.md"]);

        let again = idx.refresh().unwrap();
        assert_eq!(
            (again.added, again.updated, again.unchanged),
            (0, 0, 2),
            "{again:?}"
        );

        fs::write(data.0.join("notes/plan.txt"), "Plan the budget").unwrap();
        touch(&data.0.join("notes/plan.txt"), 2_000_000_000);
        fs::remove_file(data.0.join("notes/invoice.md")).unwrap();
        let r = idx.refresh().unwrap();
        assert_eq!((r.added, r.updated, r.removed), (0, 1, 1), "{r:?}");
        assert!(idx.search("audit", 10).unwrap().is_empty());
        assert_eq!(names(&idx.search("budget", 10).unwrap()), ["plan.txt"]);
        assert_eq!(idx.len(), 1);
    }

    #[test]
    fn update_paths_handles_what_a_watcher_reports() {
        let data = Scratch::new("upd-data");
        let store = Scratch::new("upd-store");
        let outside = Scratch::new("upd-outside");
        fs::write(data.0.join("keep.txt"), "steady words").unwrap();
        fs::write(data.0.join("edit.txt"), "old words").unwrap();
        fs::write(data.0.join("gone.txt"), "doomed words").unwrap();
        let idx = ContentIndex::open(&store.0).unwrap();
        let root = idx.add_root(&data.0).unwrap();
        idx.refresh().unwrap();
        let mut x = Extractor::default();
        let at = |n: &str| root.join(n);

        // New, edited and deleted files; one untouched; noise to ignore.
        fs::write(at("new.md"), "fresh words").unwrap();
        fs::write(at("edit.txt"), "new words entirely").unwrap();
        touch(&at("edit.txt"), 2_000_000_000);
        fs::remove_file(at("gone.txt")).unwrap();
        fs::create_dir_all(at("node_modules")).unwrap();
        fs::write(at("node_modules/x.js"), "fresh noise").unwrap();
        fs::write(outside.0.join("far.txt"), "fresh far").unwrap();
        let changed = [
            at("new.md"),
            at("edit.txt"),
            at("gone.txt"),
            at("keep.txt"),
            at("node_modules/x.js"),
            outside.0.join("far.txt"),
        ];
        let u = idx.update_paths(&mut x, &changed).unwrap();
        let r = &u.refresh;
        assert_eq!(
            (r.added, r.updated, r.removed, r.unchanged, u.needs_full),
            (1, 1, 1, 1, false),
            "{u:?}"
        );
        assert_eq!(names(&idx.search("fresh", 10).unwrap()), ["new.md"]);
        assert_eq!(names(&idx.search("entirely", 10).unwrap()), ["edit.txt"]);
        assert!(idx.search("doomed", 10).unwrap().is_empty());

        // A new folder, and a removed path that may have been one: full refresh.
        fs::create_dir_all(at("sub")).unwrap();
        assert!(idx.update_paths(&mut x, &[at("sub")]).unwrap().needs_full);
        assert!(
            idx.update_paths(&mut x, &[at("old-folder")])
                .unwrap()
                .needs_full
        );
        // A removed file of a supported type we never had: nothing to do.
        assert!(
            !idx.update_paths(&mut x, &[at("never.txt")])
                .unwrap()
                .needs_full
        );
    }

    #[test]
    fn canonical_windows_paths_become_plain() {
        assert_eq!(
            plain_path(PathBuf::from(r"\\?\C:\Users\me")),
            PathBuf::from(r"C:\Users\me")
        );
        assert_eq!(
            plain_path(PathBuf::from(r"\\?\UNC\nas\share\docs")),
            PathBuf::from(r"\\nas\share\docs")
        );
        assert_eq!(
            plain_path(PathBuf::from(r"\\?\Volume{1234}\x")),
            PathBuf::from(r"\\?\Volume{1234}\x")
        );
        assert_eq!(
            plain_path(PathBuf::from("/home/me")),
            PathBuf::from("/home/me")
        );
    }

    #[test]
    fn roots_persist_and_reopen() {
        let data = Scratch::new("roots-data");
        let store = Scratch::new("roots-store");
        fs::write(data.0.join("a.txt"), "persistent words").unwrap();
        {
            let idx = ContentIndex::open(&store.0).unwrap();
            idx.add_root(&data.0).unwrap();
            idx.add_root(&data.0).unwrap();
            idx.refresh().unwrap();
        }
        let idx = ContentIndex::open(&store.0).unwrap();
        assert_eq!(idx.roots().unwrap().len(), 1, "a root is listed once");
        assert_eq!(names(&idx.search("persistent", 5).unwrap()), ["a.txt"]);
        assert!(
            idx.add_root(&data.0.join("a.txt")).is_err(),
            "a file is not a root"
        );
    }
}
