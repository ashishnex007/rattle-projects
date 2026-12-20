//! The window's state without any drawing: the query, the rows shown and
//! the selection. Apps and settings are ranked at once on every keystroke;
//! files arrive later from goz and are kept only if they still belong to
//! the current query.

use is_providers::{Item, Kind};

/// One line of results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Item(Item),
    File { path: String, is_dir: bool },
}

impl Row {
    /// A short label for the row's kind.
    pub fn badge(&self) -> &'static str {
        match self {
            Row::Item(i) if i.kind == Kind::App => "App",
            Row::Item(_) => "Setting",
            Row::File { is_dir: true, .. } => "Folder",
            Row::File { .. } => "File",
        }
    }

    /// The main text: an app or page name, or a file's own name.
    pub fn title(&self) -> &str {
        match self {
            Row::Item(i) => &i.name,
            Row::File { path, .. } => path
                .rsplit(['\\', '/'])
                .find(|s| !s.is_empty())
                .unwrap_or(path),
        }
    }

    /// The secondary text: a settings category, or the folder holding a file.
    pub fn detail(&self) -> &str {
        match self {
            Row::Item(i) => &i.detail,
            Row::File { path, .. } => {
                let trimmed = path.trim_end_matches(['\\', '/']);
                trimmed.rfind(['\\', '/']).map_or("", |at| &trimmed[..=at])
            }
        }
    }

    /// What Ctrl+Shift+C copies: a file's path, or what opens an app or page.
    pub fn copy_text(&self) -> &str {
        match self {
            Row::Item(i) => &i.target,
            Row::File { path, .. } => path,
        }
    }
}

/// How many apps and settings, and how many files, are shown at most.
pub const LOCAL_ROWS: usize = 8;
pub const FILE_ROWS: u32 = 8;

#[derive(Default)]
pub struct Model {
    pub query: String,
    local: Vec<Row>,
    files: Vec<Row>,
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
            }
            Err(e) => {
                self.files.clear();
                self.files_note = Some(e);
            }
        }
        self.clamp();
    }

    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.local.iter().chain(self.files.iter())
    }

    pub fn len(&self) -> usize {
        self.local.len() + self.files.len()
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
