//! Result providers beside files: installed apps and Windows settings pages.
//!
//! Both are small, user-level lists (hundreds of items), so they are loaded
//! whole and ranked with `is_core::matcher` on every query. Files come from
//! goz separately (`is-goz`).

use std::io;

use is_core::matcher;

/// The settings table, embedded at build time (see data/settings.tsv).
const SETTINGS_TSV: &str = include_str!("../data/settings.tsv");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    App,
    Setting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    /// What the user sees and types: "Calculator", "Bluetooth".
    pub name: String,
    /// Other words that should find it ("wallpaper" for Background).
    pub keywords: Vec<String>,
    /// What opening it hands to the shell: `ms-settings:bluetooth`,
    /// `shell:AppsFolder\<AppUserModelID>`.
    pub target: String,
    /// A short hint shown beside the name: the settings category.
    pub detail: String,
}

/// Every Windows settings page in the table.
pub fn settings() -> Vec<Item> {
    SETTINGS_TSV
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|line| {
            let mut cols = line.split('\t');
            let mut col = || cols.next().unwrap_or("").trim().to_string();
            let (name, target, detail, keywords) = (col(), col(), col(), col());
            Item {
                kind: Kind::Setting,
                name,
                keywords: keywords
                    .split(',')
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(String::from)
                    .collect(),
                target,
                detail,
            }
        })
        .collect()
}

/// The current user's installed apps (desktop and packaged), as the Start
/// menu lists them. Duplicate names and ids are listed once.
#[cfg(windows)]
pub fn apps() -> io::Result<Vec<Item>> {
    let mut seen = std::collections::HashSet::new();
    Ok(is_winfs::apps::list()?
        .into_iter()
        .filter(|a| seen.insert((a.name.to_lowercase(), a.id.to_lowercase())))
        .map(|a| Item {
            kind: Kind::App,
            name: a.name,
            keywords: Vec::new(),
            target: format!(r"shell:AppsFolder\{}", a.id),
            detail: String::new(),
        })
        .collect())
}

#[cfg(not(windows))]
pub fn apps() -> io::Result<Vec<Item>> {
    Ok(Vec::new())
}

/// A keyword match counts a little less than a match on the name itself.
const KEYWORD_DISCOUNT: u32 = 50;

/// How well `query` finds `item`: its name, or failing that its best keyword.
pub fn score(query: &str, item: &Item) -> Option<u32> {
    let by_name = matcher::score(query, &item.name);
    let by_keyword = item
        .keywords
        .iter()
        .filter_map(|k| matcher::score(query, k))
        .max()
        .map(|s| s.saturating_sub(KEYWORD_DISCOUNT));
    by_name.max(by_keyword)
}

/// Results scoring this far below the best one are dropped: with a good
/// match on screen, letters scattered through an unrelated name are noise.
const RELATIVE_CUTOFF: u32 = 250;

/// The best `limit` items for `query`, best first, without those far below
/// the best. Ties go to apps, then to the shorter name, then alphabetically,
/// so the order is stable.
pub fn rank<'a>(query: &str, items: &'a [Item], limit: usize) -> Vec<(u32, &'a Item)> {
    let mut hits: Vec<(u32, &Item)> = items
        .iter()
        .filter_map(|i| score(query, i).map(|s| (s, i)))
        .collect();
    hits.sort_by(|(sa, a), (sb, b)| {
        sb.cmp(sa)
            .then((a.kind != Kind::App).cmp(&(b.kind != Kind::App)))
            .then(a.name.len().cmp(&b.name.len()))
            .then(a.name.cmp(&b.name))
    });
    if let Some(&(best, _)) = hits.first() {
        hits.retain(|&(s, _)| s + RELATIVE_CUTOFF >= best);
    }
    hits.truncate(limit);
    hits
}

/// Opens an item the way the Start menu would: hands its target to
/// Explorer, which launches the app or the settings page as the user.
#[cfg(windows)]
pub fn open(item: &Item) -> io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg(&item.target)
        .spawn()
        .map(|_| ())
}

#[cfg(not(windows))]
pub fn open(_item: &Item) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "opening apps and settings needs Windows",
    ))
}

/// Opens a file or folder with its default app, as double-clicking it in
/// Explorer would.
#[cfg(windows)]
pub fn open_path(path: &str) -> io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg(path)
        .spawn()
        .map(|_| ())
}

/// Opens the folder holding `path` in Explorer, with `path` selected.
#[cfg(windows)]
pub fn reveal_path(path: &str) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    // Explorer parses `/select,"<path>"` itself; std's argument quoting would
    // wrap the whole switch in quotes, which Explorer does not accept.
    if path.contains('"') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains a quote",
        ));
    }
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{path}\""))
        .spawn()
        .map(|_| ())
}

#[cfg(not(windows))]
pub fn open_path(_path: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "opening files needs Windows",
    ))
}

#[cfg(not(windows))]
pub fn reveal_path(_path: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "showing files in Explorer needs Windows",
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn settings_table_is_well_formed() {
        let all = settings();
        assert!(all.len() > 100, "{} rows", all.len());
        let mut targets = HashSet::new();
        let mut names = HashSet::new();
        for s in &all {
            assert!(!s.name.is_empty() && !s.detail.is_empty(), "{s:?}");
            assert!(s.target.starts_with("ms-settings:"), "{s:?}");
            assert!(!s.target.contains(char::is_whitespace), "{s:?}");
            assert!(
                targets.insert(s.target.clone()),
                "duplicate link {}",
                s.target
            );
            assert!(
                names.insert(s.name.to_lowercase()),
                "duplicate name {}",
                s.name
            );
        }
    }

    fn top(query: &str) -> String {
        let all = settings();
        rank(query, &all, 1)
            .first()
            .map(|(_, i)| i.name.clone())
            .unwrap_or_default()
    }

    #[test]
    fn everyday_words_find_the_right_page() {
        assert_eq!(top("bluetooth"), "Bluetooth");
        assert_eq!(top("blue"), "Bluetooth");
        assert_eq!(top("wifi"), "Wi-Fi");
        assert_eq!(top("dark mode"), "Colors");
        assert_eq!(top("wallpaper"), "Background");
        assert_eq!(top("uninstall"), "Installed apps");
        assert_eq!(top("resolution"), "Display");
        assert_eq!(top("power"), "Power & sleep");
        assert_eq!(
            top("update"),
            "Update history",
            "shortest name among the prefix matches"
        );
        assert_eq!(top("windows update"), "Windows Update");
        assert_eq!(top("defender"), "Windows Security");
    }

    #[test]
    fn a_name_match_beats_a_keyword_match() {
        let name = Item {
            kind: Kind::Setting,
            name: "Sound".into(),
            keywords: vec![],
            target: "ms-settings:sound".into(),
            detail: "Sound".into(),
        };
        let keyword = Item {
            name: "Volume mixer".into(),
            keywords: vec!["sound".into()],
            ..name.clone()
        };
        assert!(score("sound", &name).unwrap() > score("sound", &keyword).unwrap());
    }

    fn app(name: &str) -> Item {
        Item {
            kind: Kind::App,
            name: name.into(),
            keywords: vec![],
            target: format!(r"shell:AppsFolder\{name}"),
            detail: String::new(),
        }
    }

    #[test]
    fn scattered_letters_are_dropped_when_a_good_match_exists() {
        // Seen on a real machine: "calc" also matched these as subsequences.
        let items = [
            app("Calculator"),
            app("MySQL 8.0 Command Line Client"),
            app("Uninstall Calc Tools"),
        ];
        let names: Vec<&str> = rank("calc", &items, 10)
            .iter()
            .map(|(_, i)| i.name.as_str())
            .collect();
        assert_eq!(names, ["Calculator", "Uninstall Calc Tools"]);
        // With nothing better, a scattered match is still shown.
        let names: Vec<&str> = rank("mcl", &items, 10)
            .iter()
            .map(|(_, i)| i.name.as_str())
            .collect();
        assert!(
            names.contains(&"MySQL 8.0 Command Line Client"),
            "{names:?}"
        );
    }

    #[test]
    fn apps_win_ties() {
        let setting = Item {
            kind: Kind::Setting,
            name: "Camera".into(),
            keywords: vec![],
            target: "ms-settings:camera".into(),
            detail: "Devices".into(),
        };
        let app = Item {
            kind: Kind::App,
            target: r"shell:AppsFolder\Microsoft.WindowsCamera".into(),
            detail: String::new(),
            ..setting.clone()
        };
        let items = [setting, app];
        assert_eq!(rank("camera", &items, 2)[0].1.kind, Kind::App);
    }
}
