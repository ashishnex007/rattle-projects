//! The synthetic dataset model (version 1): which folders and files exist,
//! their names, sizes and modification times. Pure: no I/O.
//!
//! The model aims at the shapes a filename index cares about, as seen on a
//! real Windows machine:
//! - about one folder per ten files, depth 1 to 14 peaking around 5 to 6;
//! - heavy folders (a few hold far more files than the rest) and runs of
//!   files in the same folder;
//! - repeated names (`index.js`, `icon.png`, `README.md`) next to mostly
//!   unique ones, so names can be interned (goz measured ~31% distinct on a
//!   real disk; `distinct_file_names` in the manifest reports ours);
//! - an extension mix with per-type size ranges (videos are large, source
//!   files small), sizes spread over powers of two;
//! - modification dates over five years before [`BASE_UNIX`], skewed recent.
//!
//! Anything that changes the output for a given seed must bump
//! [`MODEL_VERSION`] and the pinned fingerprints in the tests.

use std::collections::HashSet;
use std::io::{self, Write};

use crate::rng::Rng;

/// Version of this model. Written into every manifest.
pub const MODEL_VERSION: u32 = 1;

/// 2026-12-01T00:00:00Z. Dates count back from here, not from "now", so a
/// seed gives the same dates whenever it runs.
pub const BASE_UNIX: i64 = 1_796_083_200;

const MAX_DEPTH: usize = 14;
/// Weight of each folder depth, 1 (a child of the root) to 14.
const DEPTH_WEIGHTS: [u32; MAX_DEPTH] = [2, 4, 8, 12, 14, 14, 12, 10, 8, 6, 4, 3, 2, 1];

const FOLDER_WORDS: &[&str] = &[
    "src",
    "bin",
    "obj",
    "lib",
    "include",
    "assets",
    "images",
    "img",
    "icons",
    "docs",
    "node_modules",
    "Release",
    "Debug",
    "x64",
    "x86",
    "test",
    "tests",
    "data",
    "cache",
    "logs",
    "en-US",
    "de-DE",
    "fr-FR",
    "ja-JP",
    "Resources",
    "Common",
    "Shared",
    "Tools",
    "Projects",
    "Documents",
    "Downloads",
    "Pictures",
    "Music",
    "Videos",
    "Desktop",
    "Photos",
    "Archive",
    "Backup",
    "Temp",
    "Config",
    "Settings",
    "Plugins",
    "Modules",
    "packages",
    "vendor",
    "dist",
    "build",
    "out",
    "target",
    "scripts",
    "styles",
    "components",
    "models",
    "views",
    "controllers",
    "utils",
    "helpers",
    "fonts",
    "locales",
    "templates",
    "migrations",
    "fixtures",
    "samples",
    "examples",
    "Invoices",
    "Reports",
    "Taxes",
    "Receipts",
    "Screenshots",
    "Wallpapers",
    "Drivers",
    "System",
    "Runtime",
    "Microsoft",
    "Contoso",
    "Fabrikam",
    "Northwind",
    "Adventure Works",
    "Program Data",
    "User Data",
    "Local",
    "Roaming",
    "Packages",
    "Extensions",
    "themes",
];

const WORDS: &[&str] = &[
    "report",
    "invoice",
    "summary",
    "draft",
    "final",
    "notes",
    "meeting",
    "budget",
    "plan",
    "design",
    "spec",
    "readme",
    "changelog",
    "license",
    "setup",
    "install",
    "update",
    "patch",
    "release",
    "build",
    "deploy",
    "config",
    "settings",
    "options",
    "profile",
    "user",
    "account",
    "login",
    "auth",
    "token",
    "session",
    "cache",
    "index",
    "search",
    "query",
    "result",
    "filter",
    "sort",
    "list",
    "table",
    "chart",
    "graph",
    "map",
    "route",
    "server",
    "client",
    "api",
    "service",
    "worker",
    "task",
    "job",
    "queue",
    "event",
    "handler",
    "error",
    "warning",
    "debug",
    "trace",
    "log",
    "test",
    "mock",
    "fixture",
    "sample",
    "example",
    "demo",
    "template",
    "layout",
    "theme",
    "style",
    "color",
    "font",
    "icon",
    "logo",
    "banner",
    "header",
    "footer",
    "button",
    "menu",
    "dialog",
    "window",
    "panel",
    "view",
    "model",
    "controller",
    "store",
    "state",
    "action",
    "reducer",
    "helper",
    "util",
    "parser",
    "lexer",
    "token",
    "stream",
    "buffer",
    "file",
    "folder",
    "path",
    "volume",
    "disk",
    "backup",
    "restore",
    "archive",
    "export",
    "import",
    "photo",
    "image",
    "video",
    "audio",
    "music",
    "movie",
    "holiday",
    "family",
    "wedding",
    "birthday",
    "trip",
    "beach",
    "mountain",
    "city",
    "project",
    "client",
    "contract",
    "proposal",
    "quote",
    "receipt",
    "statement",
    "tax",
    "salary",
    "resume",
];

const COMMON_STEMS: &[&str] = &[
    "index",
    "main",
    "README",
    "LICENSE",
    "icon",
    "logo",
    "__init__",
    "setup",
    "config",
    "test",
    "utils",
    "app",
    "style",
    "data",
    "package",
    "manifest",
    "settings",
    "default",
    "favicon",
    "thumbnail",
    "background",
    "styles",
    "types",
    "constants",
    "helpers",
    "Makefile",
    "CMakeLists",
    "Cargo",
    "build",
    "mod",
    "lib",
    "core",
    "common",
    "base",
    "resource",
    "strings",
    "messages",
    "en",
    "de",
    "fr",
    "ja",
    "desktop",
    "Thumbs",
    "1",
    "2",
    "3",
    "4",
    "5",
    "01",
    "02",
    "03",
    "a",
    "b",
    "c",
    "new",
    "old",
    "copy",
];

const NUMBERED_PREFIXES: &[&str] = &[
    "IMG_",
    "DSC_",
    "Screenshot ",
    "file",
    "page",
    "part",
    "chunk",
    "scan",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Code,
    Text,
    Binary,
    Image,
    Video,
    Audio,
    Document,
    Archive,
    NoExtension,
}

impl Kind {
    /// Range of the size's power of two, `lo..hi`.
    fn size_exponents(self) -> (u64, u64) {
        match self {
            Kind::Code => (8, 17),
            Kind::Text => (6, 18),
            Kind::Binary => (10, 24),
            Kind::Image => (10, 22),
            Kind::Video => (20, 31),
            Kind::Audio => (16, 24),
            Kind::Document => (12, 23),
            Kind::Archive => (14, 28),
            Kind::NoExtension => (0, 20),
        }
    }
}

/// Extension, its kind, and its weight in the mix.
const EXTENSIONS: &[((&str, Kind), u32)] = &[
    (("js", Kind::Code), 10),
    (("ts", Kind::Code), 4),
    (("py", Kind::Code), 5),
    (("rs", Kind::Code), 2),
    (("h", Kind::Code), 6),
    (("c", Kind::Code), 3),
    (("cpp", Kind::Code), 3),
    (("cs", Kind::Code), 4),
    (("java", Kind::Code), 2),
    (("go", Kind::Code), 1),
    (("txt", Kind::Text), 4),
    (("md", Kind::Text), 3),
    (("json", Kind::Text), 8),
    (("xml", Kind::Text), 6),
    (("yml", Kind::Text), 2),
    (("html", Kind::Text), 3),
    (("css", Kind::Text), 2),
    (("log", Kind::Text), 3),
    (("ini", Kind::Text), 1),
    (("dll", Kind::Binary), 10),
    (("exe", Kind::Binary), 3),
    (("mui", Kind::Binary), 5),
    (("pdb", Kind::Binary), 2),
    (("sys", Kind::Binary), 1),
    (("png", Kind::Image), 10),
    (("jpg", Kind::Image), 6),
    (("svg", Kind::Image), 3),
    (("ico", Kind::Image), 2),
    (("gif", Kind::Image), 1),
    (("webp", Kind::Image), 1),
    (("mp4", Kind::Video), 1),
    (("mkv", Kind::Video), 1),
    (("mov", Kind::Video), 1),
    (("mp3", Kind::Audio), 1),
    (("wav", Kind::Audio), 1),
    (("pdf", Kind::Document), 2),
    (("docx", Kind::Document), 1),
    (("xlsx", Kind::Document), 1),
    (("pptx", Kind::Document), 1),
    (("zip", Kind::Archive), 1),
    (("cab", Kind::Archive), 1),
    (("msi", Kind::Archive), 1),
    (("", Kind::NoExtension), 3),
];

/// One folder or file. Folders come first in [`Dataset::entries`], each
/// after its parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Index of the parent folder in [`Dataset::entries`]; `None` for a
    /// child of the dataset root.
    pub parent: Option<u32>,
    pub name: String,
    pub is_dir: bool,
    /// Logical size in bytes (0 for folders).
    pub size: u64,
    /// Modification time, Unix seconds (0 for folders: not set).
    pub mtime: i64,
}

pub struct Dataset {
    pub seed: u64,
    pub files: usize,
    pub dirs: usize,
    pub entries: Vec<Entry>,
}

impl Dataset {
    /// Plans `files` files (and about `files / 10` folders) for `seed`.
    pub fn plan(files: usize, seed: u64) -> Dataset {
        let mut rng = Rng::new(seed);
        let dirs = (files / 10).max(1);
        let mut entries: Vec<Entry> = Vec::with_capacity(dirs + files);
        let mut taken: HashSet<(Option<u32>, String)> = HashSet::new();
        let mut by_depth: Vec<Vec<u32>> = vec![Vec::new(); MAX_DEPTH];
        let mut heavy: Vec<u32> = Vec::new();

        let depth_table: Vec<(usize, u32)> = DEPTH_WEIGHTS
            .iter()
            .enumerate()
            .map(|(i, w)| (i + 1, *w))
            .collect();

        for _ in 0..dirs {
            let mut depth = *rng.weighted(&depth_table);
            // A folder at depth d needs a parent at depth d - 1.
            while depth > 1 && by_depth[depth - 2].is_empty() {
                depth -= 1;
            }
            let parent = if depth == 1 {
                None
            } else {
                let level = &by_depth[depth - 2];
                // Sometimes the newest folder of that level: makes some
                // folders bushier than others.
                let pick = if rng.percent(20) {
                    level.len() - 1
                } else {
                    rng.index(level.len())
                };
                Some(level[pick])
            };
            let base = folder_name(&mut rng);
            let name = unique_name(&mut taken, parent, &base, "");
            let id = entries.len() as u32;
            entries.push(Entry {
                parent,
                name,
                is_dir: true,
                size: 0,
                mtime: 0,
            });
            by_depth[depth - 1].push(id);
            if rng.percent(2) {
                heavy.push(id);
            }
        }
        if heavy.is_empty() {
            heavy.push(0);
        }

        let mut previous: u32 = 0;
        for _ in 0..files {
            let dir = if rng.percent(60) {
                previous
            } else if rng.percent(25) {
                heavy[rng.index(heavy.len())]
            } else {
                rng.index(dirs) as u32
            };
            previous = dir;
            let stem = file_stem(&mut rng);
            let (ext, kind) = file_extension(&mut rng, &stem);
            let name = unique_name(&mut taken, Some(dir), &stem, ext);
            let size = file_size(&mut rng, kind);
            // Uniform below a uniform bound: skewed towards recent dates.
            let bound = rng.below(5 * 365 + 1) + 1;
            let age_days = rng.below(bound);
            let mtime = BASE_UNIX - (age_days * 86_400 + rng.below(86_400)) as i64;
            entries.push(Entry {
                parent: Some(dir),
                name,
                is_dir: false,
                size,
                mtime,
            });
        }

        Dataset {
            seed,
            files,
            dirs,
            entries,
        }
    }

    /// Path of entry `i` relative to the dataset root, `/`-separated.
    pub fn path(&self, i: usize) -> String {
        let mut parts = vec![self.entries[i].name.as_str()];
        let mut at = self.entries[i].parent;
        while let Some(p) = at {
            parts.push(&self.entries[p as usize].name);
            at = self.entries[p as usize].parent;
        }
        parts.reverse();
        parts.join("/")
    }

    /// Number of distinct file names, compared case-insensitively.
    pub fn distinct_file_names(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| !e.is_dir)
            .map(|e| e.name.to_ascii_lowercase())
            .collect::<HashSet<_>>()
            .len()
    }

    /// Writes the manifest: a header line, then `d<TAB>path` per folder and
    /// `f<TAB>path<TAB>size<TAB>mtime` per file, in plan order. It is the
    /// ground truth benchmarks check result counts against.
    pub fn write_manifest(&self, mut w: impl Write) -> io::Result<()> {
        writeln!(
            w,
            "# isbench-manifest model={MODEL_VERSION} seed={} files={} dirs={} \
             distinct_file_names={} base_unix={BASE_UNIX}",
            self.seed,
            self.files,
            self.dirs,
            self.distinct_file_names(),
        )?;
        for (i, e) in self.entries.iter().enumerate() {
            if e.is_dir {
                writeln!(w, "d\t{}", self.path(i))?;
            } else {
                writeln!(w, "f\t{}\t{}\t{}", self.path(i), e.size, e.mtime)?;
            }
        }
        Ok(())
    }
}

/// Most stems keep to one extension (`IMG_0042` is a picture, `README` is
/// text): 70% of the time the stem's own preferred extension, picked by a
/// generator seeded from the stem, otherwise any extension.
fn file_extension(rng: &mut Rng, stem: &str) -> (&'static str, Kind) {
    if rng.percent(70) {
        let hash = stem.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        *Rng::new(hash).weighted(EXTENSIONS)
    } else {
        *rng.weighted(EXTENSIONS)
    }
}

fn folder_name(rng: &mut Rng) -> String {
    let word = FOLDER_WORDS[rng.index(FOLDER_WORDS.len())];
    match rng.below(10) {
        0..=6 => word.to_string(),
        7 => format!("{word} {}", 2015 + rng.below(12)),
        8 => format!("{word}_{}", rng.below(100)),
        _ => format!("{word}-{}", WORDS[rng.index(WORDS.len())]),
    }
}

fn file_stem(rng: &mut Rng) -> String {
    match rng.below(100) {
        0..=44 => COMMON_STEMS[rng.index(COMMON_STEMS.len())].to_string(),
        45..=54 => {
            let prefix = NUMBERED_PREFIXES[rng.index(NUMBERED_PREFIXES.len())];
            format!("{prefix}{:04}", rng.below(1_000))
        }
        _ => {
            let a = WORDS[rng.index(WORDS.len())];
            if rng.percent(67) {
                let n = rng.below(20);
                if n < 10 {
                    a.to_string()
                } else {
                    format!("{a}{n}")
                }
            } else {
                let b = WORDS[rng.index(WORDS.len())];
                match rng.below(4) {
                    0 => format!("{a}_{b}"),
                    1 => format!("{a}-{b}"),
                    2 => format!("{a} {b}"),
                    _ => format!("{}{}", capitalise(a), capitalise(b)),
                }
            }
        }
    }
}

fn capitalise(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

fn file_size(rng: &mut Rng, kind: Kind) -> u64 {
    if rng.percent(2) {
        return 0;
    }
    let (lo, hi) = kind.size_exponents();
    let e = lo + rng.below(hi - lo);
    (1u64 << e) + rng.below(1u64 << e)
}

/// `stem.ext` (or `stem` with no extension), made unique among its siblings
/// case-insensitively, as NTFS sees names, by adding ` (2)`, ` (3)`, ...
fn unique_name(
    taken: &mut HashSet<(Option<u32>, String)>,
    parent: Option<u32>,
    stem: &str,
    ext: &str,
) -> String {
    let join = |stem: &str| {
        if ext.is_empty() {
            stem.to_string()
        } else {
            format!("{stem}.{ext}")
        }
    };
    let mut name = join(stem);
    let mut n = 2;
    while !taken.insert((parent, name.to_ascii_lowercase())) {
        name = join(&format!("{stem} ({n})"));
        n += 1;
    }
    name
}

/// Whether Windows accepts `name` as one path component unchanged.
#[cfg(test)]
pub fn valid_windows_name(name: &str) -> bool {
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let device = name.split('.').next().unwrap_or("").trim_end();
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && !RESERVED.iter().any(|r| r.eq_ignore_ascii_case(device))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FNV-1a over the manifest: a fingerprint of everything a seed decides.
    fn fingerprint(ds: &Dataset) -> u64 {
        let mut bytes = Vec::new();
        ds.write_manifest(&mut bytes).unwrap();
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    #[test]
    fn same_seed_same_dataset_on_every_platform() {
        // Pinned values: if this fails, the model changed. Bump
        // MODEL_VERSION and update the values on purpose.
        assert_eq!(fingerprint(&Dataset::plan(1_000, 1)), 479073776309270858);
        assert_eq!(fingerprint(&Dataset::plan(20_000, 7)), 4323097546850325107);
    }

    #[test]
    fn different_seeds_differ() {
        assert_ne!(
            fingerprint(&Dataset::plan(1_000, 1)),
            fingerprint(&Dataset::plan(1_000, 2))
        );
    }

    #[test]
    fn counts_are_exact() {
        for files in [1, 9, 10, 1_000, 12_345] {
            let ds = Dataset::plan(files, 3);
            assert_eq!(ds.entries.iter().filter(|e| !e.is_dir).count(), files);
            assert_eq!(ds.entries.iter().filter(|e| e.is_dir).count(), ds.dirs);
            assert_eq!(ds.dirs, (files / 10).max(1));
        }
    }

    #[test]
    fn tree_is_well_formed() {
        let ds = Dataset::plan(50_000, 11);
        let mut seen = HashSet::new();
        for (i, e) in ds.entries.iter().enumerate() {
            if let Some(p) = e.parent {
                assert!((p as usize) < i, "parent after child at {i}");
                assert!(ds.entries[p as usize].is_dir, "parent of {i} is a file");
            }
            if e.is_dir {
                assert!(i < ds.dirs, "folder after the files at {i}");
            }
            assert!(valid_windows_name(&e.name), "invalid name {:?}", e.name);
            assert!(
                seen.insert((e.parent, e.name.to_ascii_lowercase())),
                "duplicate sibling {:?}",
                ds.path(i)
            );
            let depth = ds.path(i).split('/').count();
            assert!(depth <= MAX_DEPTH + 1, "too deep: {}", ds.path(i));
        }
    }

    #[test]
    fn shape_is_in_the_intended_ranges() {
        let ds = Dataset::plan(100_000, 5);
        let ratio = ds.distinct_file_names() as f64 / ds.files as f64;
        assert!((0.15..=0.5).contains(&ratio), "distinct name ratio {ratio}");
        let mtimes = ds.entries.iter().filter(|e| !e.is_dir).map(|e| e.mtime);
        assert!(
            mtimes
                .clone()
                .all(|t| t <= BASE_UNIX && t > BASE_UNIX - 6 * 365 * 86_400)
        );
        let max_size = ds.entries.iter().map(|e| e.size).max().unwrap();
        assert!(max_size >= 1 << 30, "no large files: max {max_size}");
    }

    #[test]
    fn windows_name_rules() {
        for ok in [
            "a",
            "report.pdf",
            "Screenshot 0001.png",
            "CONTROL.txt",
            "con-x",
        ] {
            assert!(valid_windows_name(ok), "{ok}");
        }
        for bad in [
            "", "a.", "a ", "a:b", "x?y", "CON", "con.txt", "LPT1.log", "nul ",
        ] {
            assert!(!valid_windows_name(bad), "{bad}");
        }
    }
}
