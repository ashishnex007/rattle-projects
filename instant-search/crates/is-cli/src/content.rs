//! `is content ...`: words inside documents, in the folders the user adds.

use std::path::{Path, PathBuf};
use std::time::Instant;

use is_content::{
    ContentIndex,
    extract::{self, Extractor},
};

/// The index folder: `IS_CONTENT_DIR` if set (tests, experiments), else the
/// per-user default.
fn index_dir() -> Result<PathBuf, String> {
    std::env::var_os("IS_CONTENT_DIR")
        .map(PathBuf::from)
        .or_else(is_content::default_dir)
        .ok_or_else(|| {
            "cannot tell where to keep the content index (no LOCALAPPDATA or HOME)".into()
        })
}

/// The index for writing (created if needed): add, refresh.
fn index() -> Result<ContentIndex, String> {
    let dir = index_dir()?;
    ContentIndex::open(&dir)
        .map_err(|e| format!("opening the content index in {}: {e}", dir.display()))
}

/// The index for reading only: search, status. Never creates one, so a
/// reader cannot start an empty index where the background indexer writes.
fn existing_index() -> Result<ContentIndex, String> {
    let dir = index_dir()?;
    ContentIndex::open_existing(&dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            "no content index yet: add a folder with `is content add FOLDER`".into()
        }
        _ => format!("opening the content index in {}: {e}", dir.display()),
    })
}

pub fn add(folder: &str) -> Result<(), String> {
    let idx = index()?;
    let root = idx
        .add_root(Path::new(folder))
        .map_err(|e| format!("{folder}: {e}"))?;
    println!("added {}", root.display());
    refresh_with(&idx)
}

pub fn refresh() -> Result<(), String> {
    refresh_with(&index()?)
}

fn refresh_with(idx: &ContentIndex) -> Result<(), String> {
    if idx.roots().map_err(|e| e.to_string())?.is_empty() {
        return Err("no folders yet: add one with `is content add FOLDER`".into());
    }
    let started = Instant::now();
    let r = idx.refresh().map_err(|e| format!("indexing: {e}"))?;
    println!(
        "{} added, {} updated, {} unchanged, {} removed, {} without text in {:.1} s; {} files known",
        r.added,
        r.updated,
        r.unchanged,
        r.removed,
        r.skipped,
        started.elapsed().as_secs_f64(),
        idx.len(),
    );
    list("could not read", &r.failed);
    list("no text from", &r.unreadable);
    Ok(())
}

/// The first few problems of one kind, then a count of the rest.
fn list(what: &str, problems: &[(PathBuf, String)]) {
    for (path, why) in problems.iter().take(10) {
        eprintln!("  {what} {}: {why}", path.display());
    }
    if problems.len() > 10 {
        eprintln!("  ... and {} more", problems.len() - 10);
    }
}

pub fn search(query: &str, limit: usize) -> Result<(), String> {
    let idx = existing_index()?;
    let started = Instant::now();
    let hits = idx.search(query, limit).map_err(|e| e.to_string())?;
    let took = started.elapsed();
    let terms = snippet_terms(query);
    let words: Vec<&str> = terms.iter().map(String::as_str).collect();
    let mut extractor = Extractor::default();
    for hit in &hits {
        println!("{}", hit.path);
        // The index keeps no text: cut the snippet from the file itself.
        if let Ok(Ok(text)) = extractor.extract(Path::new(&hit.path))
            && let Some(s) = extract::snippet(&text, &words, 100)
        {
            println!("    {s}");
        }
    }
    eprintln!(
        "({} results in {:.1} ms)",
        hits.len(),
        took.as_secs_f64() * 1000.0
    );
    Ok(())
}

/// What a snippet should centre on: each "quoted phrase" whole, and the
/// other words, without operators (AND, OR, NOT) or excluded (-word) terms.
fn snippet_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for (i, part) in query.split('"').enumerate() {
        if i % 2 == 1 {
            if !part.trim().is_empty() {
                terms.push(part.trim().to_string());
            }
            continue;
        }
        terms.extend(
            part.split_whitespace()
                .filter(|w| !matches!(*w, "AND" | "OR" | "NOT") && !w.starts_with('-'))
                .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
                .filter(|w| !w.is_empty()),
        );
    }
    terms
}

pub fn status() -> Result<(), String> {
    let idx = existing_index()?;
    let roots = idx.roots().map_err(|e| e.to_string())?;
    println!("{} files indexed in {} folders", idx.len(), roots.len());
    for root in roots {
        println!("  {}", root.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::snippet_terms;

    #[test]
    fn phrases_stay_whole_and_operators_go() {
        assert_eq!(
            snippet_terms(r#"invoice "journal replay" -draft OR total"#),
            ["invoice", "journal replay", "total"]
        );
        assert_eq!(snippet_terms("plain words"), ["plain", "words"]);
    }
}
