//! Content search: the words inside the user's documents, in folders they
//! choose (docs/ASSESSMENT.md §4.1, decisions/0001).
//!
//! Runs as the user, never elevated, so it only reads files the user can
//! read. The index holds words, not text: snippets are cut from the file
//! itself when a result is shown.

pub mod extract;
pub mod index;
mod office;
pub mod pdf;

use std::path::PathBuf;

pub use index::{ContentIndex, Hit, Refresh};

/// Where the index lives: `%LOCALAPPDATA%\InstantSearch\content` on Windows,
/// `$XDG_DATA_HOME/instantsearch/content` (or `~/.local/share/...`) elsewhere.
pub fn default_dir() -> Option<PathBuf> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return Some(PathBuf::from(local).join("InstantSearch").join("content"));
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share"))
        })?;
    Some(data.join("instantsearch").join("content"))
}
