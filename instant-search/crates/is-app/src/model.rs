//! The window's state without any drawing: the query, the rows shown and
//! the selection. Apps and settings are ranked at once on every keystroke;
//! files (by name, from goz) and content matches (words inside files, from
//! the content index) arrive later, and are kept only if they still belong
//! to the current query. A file listed by name is not listed again as a
//! content match.

use is_providers::{Item, Kind};

/// One line of results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Item(Item),
    File {
        path: String,
        is_dir: bool,
    },
    /// A file whose contents match, with a snippet once one is cut.
    Content {
        path: String,
        snippet: Option<String>,
    },
}

impl Row {
    /// A short label for the row's kind.
    pub fn badge(&self) -> &'static str {
        match self {
            Row::Item(i) if i.kind == Kind::App => "App",
            Row::Item(_) => "Setting",
            Row::File { is_dir: true, .. } => "Folder",
            Row::File { .. } => "File",
            Row::Content { .. } => "In file",
        }
    }

    /// The main text: an app or page name, or a file's own name.
    pub fn title(&self) -> &str {
        match self {
            Row::Item(i) => &i.name,
            Row::File { path, .. } | Row::Content { path, .. } => path
                .rsplit(['\\', '/'])
                .find(|s| !s.is_empty())
                .unwrap_or(path),
        }
    }

    /// The secondary text: a settings category, a content match's snippet,
    /// or the folder holding a file.
    pub fn detail(&self) -> &str {
        match self {
            Row::Item(i) => &i.detail,
            Row::Content {
                snippet: Some(s), ..
            } => s,
            Row::File { path, .. } | Row::Content { path, .. } => {
                let trimmed = path.trim_end_matches(['\\', '/']);
                trimmed.rfind(['\\', '/']).map_or("", |at| &trimmed[..=at])
            }
        }
    }

    /// What Ctrl+Shift+C copies: a file's path, or what opens an app or page.
    pub fn copy_text(&self) -> &str {
        match self {
            Row::Item(i) => &i.target,
            Row::File { path, .. } | Row::Content { path, .. } => path,
        }
    }
}

/// How many apps and settings, and how many files, are shown at most.
pub const LOCAL_ROWS: usize = 8;
pub const FILE_ROWS: u32 = 8;
/// How many content matches are shown at most.
pub const CONTENT_ROWS: usize = 5;

#[derive(Default)]
pub struct Model {
    pub query: String,
    local: Vec<Row>,
    files: Vec<Row>,
    content: Vec<Row>,
    selected: usize,
    /// Why there are no files, when goz could not answer.
    pub files_note: Option<String>,
}

impl Model {
    /// Takes a new query: ranks `items` for it at once, and drops the files
    /// of the previous query (new ones are on their way).
    pub fn set_query(&mut self, query: &str, items: &[Item]) {
        self.query = query.to_string();
        self.files.clear();
        self.content.clear();
        self.files_note = None;
        self.rerank(items);
        self.selected = 0;
    }

    /// Ranks `items` again for the current query (when the app list arrives).
    pub fn rerank(&mut self, items: &[Item]) {
        self.local = if self.query.trim().is_empty() {
            Vec::new()
        } else {
            is_providers::rank(&self.query, items, LOCAL_ROWS)
                .into_iter()
                .map(|(_, i)| Row::Item(i.clone()))
                .collect()
        };
        self.clamp();
    }

    /// Files from goz for `for_query`: kept only if that is still the query.
    pub fn set_files(&mut self, for_query: &str, files: Result<Vec<(String, bool)>, String>) {
        if for_query != self.query {
            return;
        }
        match files {
            Ok(files) => {
                self.files = files
                    .into_iter()
                    .map(|(path, is_dir)| Row::File { path, is_dir })
                    .collect();
                self.files_note = None;
                let files = &self.files;
                self.content.retain(|c| !listed(files, c.copy_text()));
            }
            Err(e) => {
                self.files.clear();
                self.files_note = Some(e);
            }
        }
        self.clamp();
    }

    /// Content matches for `for_query`: kept only if that is still the
    /// query, and without files already listed by name.
    pub fn set_content(&mut self, for_query: &str, hits: Vec<(String, Option<String>)>) {
        if for_query != self.query {
            return;
        }
        self.content = hits
            .into_iter()
            .filter(|(path, _)| !listed(&self.files, path))
            .take(CONTENT_ROWS)
            .map(|(path, snippet)| Row::Content { path, snippet })
            .collect();
        self.clamp();
    }

    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.local
            .iter()
            .chain(self.files.iter())
            .chain(self.content.iter())
    }

    pub fn len(&self) -> usize {
        self.local.len() + self.files.len() + self.content.len()
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn selected(&self) -> Option<&Row> {
        self.rows().nth(self.selected)
    }

    /// Moves the selection by `delta` rows, stopping at either end.
    pub fn move_selection(&mut self, delta: isize) {
        let last = self.len().saturating_sub(1) as isize;
        self.selected = (self.selected as isize + delta).clamp(0, last.max(0)) as usize;
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index;
        self.clamp();
    }

    fn clamp(&mut self) {
        self.selected = self.selected.min(self.len().saturating_sub(1));
    }
}

/// Whether `path` is among `files` (Windows paths: case-insensitive).
fn listed(files: &[Row], path: &str) -> bool {
    files
        .iter()
        .any(|f| f.copy_text().eq_ignore_ascii_case(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(name: &str) -> Item {
        Item {
            kind: Kind::Setting,
            name: name.into(),
            keywords: vec![],
            target: format!("ms-settings:{}", name.to_lowercase()),
            detail: "System".into(),
        }
    }

    fn items() -> Vec<Item> {
        ["Bluetooth", "Display", "Sound", "Storage"]
            .map(setting)
            .to_vec()
    }

    #[test]
    fn typing_ranks_apps_and_settings_at_once() {
        let mut m = Model::default();
        m.set_query("blue", &items());
        assert_eq!(m.rows().map(Row::title).collect::<Vec<_>>(), ["Bluetooth"]);
        m.set_query("", &items());
        assert_eq!(m.len(), 0, "an empty query shows nothing");
    }

    #[test]
    fn files_for_an_old_query_are_ignored() {
        let mut m = Model::default();
        m.set_query("s", &items());
        m.set_query("so", &items());
        m.set_files("s", Ok(vec![(r"C:\stale.txt".into(), false)]));
        assert!(m.rows().all(|r| r.badge() != "File"), "stale files shown");
        m.set_files("so", Ok(vec![(r"C:\music\song.mp3".into(), false)]));
        let titles: Vec<&str> = m.rows().map(Row::title).collect();
        assert_eq!(
            titles,
            ["Sound", "song.mp3"],
            "apps and settings first, then files"
        );
    }

    #[test]
    fn a_goz_error_becomes_a_note() {
        let mut m = Model::default();
        m.set_query("x", &items());
        m.set_files("x", Err("goz is not running".into()));
        assert_eq!(m.files_note.as_deref(), Some("goz is not running"));
        m.set_query("xy", &items());
        assert_eq!(m.files_note, None, "a new query clears the old note");
    }

    #[test]
    fn selection_stays_in_range() {
        let mut m = Model::default();
        m.move_selection(1);
        assert_eq!(
            (m.selected_index(), m.selected()),
            (0, None),
            "nothing to select"
        );
        m.set_query("s", &items());
        m.set_files(
            "s",
            Ok(vec![(r"C:\a\s1".into(), false), (r"C:\a\s2".into(), true)]),
        );
        let n = m.len();
        m.move_selection(100);
        assert_eq!(m.selected_index(), n - 1);
        m.move_selection(-100);
        assert_eq!(m.selected_index(), 0);
        m.select(n - 1);
        m.set_files("s", Ok(vec![]));
        assert!(
            m.selected_index() < m.len(),
            "selection follows rows that went away"
        );
    }

    #[test]
    fn content_matches_come_last_without_files_listed_by_name() {
        let mut m = Model::default();
        m.set_query("sound", &items());
        m.set_content(
            "sound",
            vec![
                (
                    r"C:\docs\notes.txt".into(),
                    Some("…the sound check…".into()),
                ),
                (r"C:\music\Sound.txt".into(), None),
            ],
        );
        // The second content match is also found by name: listed once, as a file.
        m.set_files("sound", Ok(vec![(r"C:\Music\sound.TXT".into(), false)]));
        let shown: Vec<(&str, &str)> = m.rows().map(|r| (r.badge(), r.title())).collect();
        assert_eq!(
            shown,
            [
                ("Setting", "Sound"),
                ("File", "sound.TXT"),
                ("In file", "notes.txt")
            ]
        );
        assert_eq!(
            m.rows().last().unwrap().detail(),
            "…the sound check…",
            "the snippet is the detail"
        );

        // Same rule the other way round: files first, then content.
        m.set_query("sound", &items());
        m.set_files("sound", Ok(vec![(r"C:\a\x.txt".into(), false)]));
        m.set_content(
            "sound",
            vec![(r"c:\A\X.txt".into(), None), (r"C:\b\y.md".into(), None)],
        );
        assert_eq!(m.rows().filter(|r| r.badge() == "In file").count(), 1);
        // A content match without its snippet yet shows its folder.
        assert_eq!(m.rows().last().unwrap().detail(), r"C:\b\");
    }

    #[test]
    fn content_for_an_old_query_is_ignored_and_capped() {
        let mut m = Model::default();
        m.set_query("abc", &items());
        m.set_content("ab", vec![(r"C:\old.txt".into(), None)]);
        assert_eq!(m.len(), 0);
        let many = (0..20).map(|i| (format!(r"C:\f{i}.txt"), None)).collect();
        m.set_content("abc", many);
        assert_eq!(m.len(), CONTENT_ROWS);
    }

    #[test]
    fn file_rows_split_name_and_folder() {
        let f = Row::File {
            path: r"C:\Users\me\report.pdf".into(),
            is_dir: false,
        };
        assert_eq!(
            (f.badge(), f.title(), f.detail()),
            ("File", "report.pdf", r"C:\Users\me\")
        );
        let d = Row::File {
            path: r"D:\Projects\".into(),
            is_dir: true,
        };
        assert_eq!(
            (d.badge(), d.title(), d.detail()),
            ("Folder", "Projects", r"D:\")
        );
        assert_eq!(f.copy_text(), r"C:\Users\me\report.pdf");
    }
}
