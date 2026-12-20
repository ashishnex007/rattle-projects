//! Text out of files. Plain-text formats only for now (notes, Markdown,
//! code, JSON, XML, HTML, CSV, logs); PDF and Office documents come later.
//!
//! Everything here is defensive: files are capped in size, anything that
//! looks binary is skipped, and text that is not valid UTF-8 or UTF-16 is
//! decoded lossily rather than rejected.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// Larger files are skipped: they are rarely worth searching by content
/// (logs, dumps, generated data) and cost the most to index.
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Extensions read as text, lower case.
const TEXT: &[&str] = &[
    "txt", "text", "md", "markdown", "rst", "org", "log", "csv", "tsv", "json", "jsonc", "yaml",
    "yml", "toml", "ini", "cfg", "conf", "xml", "html", "htm", "css", "scss", "js", "mjs", "cjs",
    "jsx", "ts", "tsx", "py", "rs", "go", "java", "kt", "kts", "c", "h", "cc", "cpp", "hpp", "cs",
    "fs", "rb", "php", "sh", "bash", "ps1", "psm1", "bat", "cmd", "sql", "swift", "lua", "r",
    "scala", "dart", "vue", "svelte", "tex", "srt", "vtt",
];

/// Whether files with this name are indexed at all.
pub fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| TEXT.iter().any(|t| t.eq_ignore_ascii_case(e)))
}

/// Why a supported file produced no text.
#[derive(Debug, PartialEq, Eq)]
pub enum Skip {
    TooLarge(u64),
    Binary,
}

/// The file's text, or why there is none to index.
pub fn extract(path: &Path) -> io::Result<Result<String, Skip>> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    if len > MAX_BYTES {
        return Ok(Err(Skip::TooLarge(len)));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_BYTES).read_to_end(&mut bytes)?;
    let Some(text) = decode(&bytes) else {
        return Ok(Err(Skip::Binary));
    };
    let is_html = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    Ok(Ok(if is_html { strip_tags(&text) } else { text }))
}

/// Bytes to text: UTF-16 by its byte-order mark, otherwise UTF-8 (lossy).
/// `None` when the bytes look binary (a NUL byte in UTF-8 text).
fn decode(bytes: &[u8]) -> Option<String> {
    let utf16 = |rest: &[u8], le: bool| {
        // A trailing odd byte, if any, is dropped.
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| {
                if le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => Some(utf16(rest, true)),
        [0xFE, 0xFF, rest @ ..] => Some(utf16(rest, false)),
        _ => {
            let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
            let sample = &body[..body.len().min(8192)];
            if sample.contains(&0) {
                return None;
            }
            Some(String::from_utf8_lossy(body).into_owned())
        }
    }
}

/// Drops HTML markup and the contents of `<script>` and `<style>`, keeping
/// the text between tags. Crude on purpose: good enough to search words.
fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let lower = html.to_ascii_lowercase();
    let mut i = 0;
    while i < html.len() {
        if html.as_bytes()[i] == b'<' {
            let skip_block = ["script", "style"]
                .iter()
                .find(|t| lower[i + 1..].starts_with(*t));
            let end = match skip_block {
                Some(tag) => lower[i..].find(&format!("</{tag}")).map(|e| i + e),
                None => None,
            };
            let from = end.unwrap_or(i);
            match html[from..].find('>') {
                Some(close) => i = from + close + 1,
                None => break,
            }
            out.push(' ');
        } else {
            let next = html[i..].find('<').map_or(html.len(), |n| i + n);
            out.push_str(&html[i..next]);
            i = next;
        }
    }
    out
}

/// Occurrences looked at per term when choosing where to cut a snippet.
const MAX_HITS_PER_TERM: usize = 200;

/// A short piece of `text` for showing beside a result: where the most of
/// `terms` (words, or phrases kept whole) occur close together, the earliest
/// such place on a tie. `None` when no term occurs literally.
pub fn snippet(text: &str, terms: &[&str], width: usize) -> Option<String> {
    let lower = text.to_lowercase();
    let terms: Vec<String> = terms
        .iter()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    // Byte offsets in `lower` of each term's occurrences.
    let hits: Vec<Vec<usize>> = terms
        .iter()
        .map(|t| {
            lower
                .match_indices(t.as_str())
                .map(|(i, _)| i)
                .take(MAX_HITS_PER_TERM)
                .collect()
        })
        .collect();
    let reach = width * 2 / 3;
    let mut best: Option<(usize, usize)> = None; // (distinct terms nearby, offset)
    for &at in hits.iter().flatten() {
        let nearby = hits
            .iter()
            .filter(|h| h.iter().any(|&o| o + width / 3 >= at && o <= at + reach))
            .count();
        if best.is_none_or(|(n, b)| nearby > n || (nearby == n && at < b)) {
            best = Some((nearby, at));
        }
    }
    let (_, at) = best?;
    // Work in chars from here: `lower` and `text` can differ in byte length.
    let chars: Vec<char> = text.chars().collect();
    // Lower-casing can change the character count (Turkish İ), so clamp.
    let centre = lower[..at].chars().count().min(chars.len());
    let start = centre.saturating_sub(width / 3);
    let end = (start + width).min(chars.len());
    let piece: String = chars[start..end].iter().collect();
    let piece = piece.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(format!(
        "{}{piece}{}",
        if start > 0 { "…" } else { "" },
        if end < chars.len() { "…" } else { "" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("is-content-extract-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn which_files_are_supported() {
        assert!(supported(Path::new(r"C:\notes\todo.MD")));
        assert!(supported(Path::new("src/main.rs")));
        assert!(!supported(Path::new("photo.jpg")));
        assert!(!supported(Path::new("Makefile")));
    }

    #[test]
    fn decodes_utf8_utf16_and_bom() {
        assert_eq!(decode(b"plain").as_deref(), Some("plain"));
        assert_eq!(decode(b"\xEF\xBB\xBFwith bom").as_deref(), Some("with bom"));
        let le: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("hé".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode(&le).as_deref(), Some("hé"));
        let be: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain("hé".encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        assert_eq!(decode(&be).as_deref(), Some("hé"));
        assert_eq!(
            decode(b"bad \xFF byte").as_deref(),
            Some("bad \u{FFFD} byte")
        );
        assert_eq!(decode(b"MZ\x90\x00\x03"), None, "binary");
    }

    #[test]
    fn html_keeps_text_and_drops_markup_and_scripts() {
        let text = strip_tags(
            "<html><head><style>p{color:red}</style><script>var secret=1;</script></head><body><p>Invoice <b>4711</b></p></body></html>",
        );
        let words: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(words, ["Invoice", "4711"]);
    }

    #[test]
    fn extract_skips_binary_and_large_files() {
        assert_eq!(
            extract(&temp("a.txt", b"hello world")).unwrap(),
            Ok("hello world".into())
        );
        assert_eq!(
            extract(&temp("b.txt", b"\x00\x01\x02")).unwrap(),
            Err(Skip::Binary)
        );
        let big = vec![b'a'; (MAX_BYTES + 1) as usize];
        assert_eq!(
            extract(&temp("c.log", &big)).unwrap(),
            Err(Skip::TooLarge(MAX_BYTES + 1))
        );
    }

    #[test]
    fn snippets_centre_on_the_first_word_found() {
        let text =
            "The quarterly report is attached. Please check the invoice totals before Friday.";
        let s = snippet(text, &["invoice"], 30).unwrap();
        assert!(s.contains("invoice"), "{s}");
        assert!(s.starts_with('…') && s.ends_with('…'), "{s}");
        assert_eq!(snippet(text, &["missing"], 30), None);
        assert!(
            snippet("Ünïcode café text", &["CAFÉ"], 8)
                .unwrap()
                .contains("café")
        );
    }

    #[test]
    fn snippets_prefer_where_the_terms_meet() {
        let filler = "lorem ipsum dolor sit amet ".repeat(10);
        let text = format!(
            "A data model comes first. {filler} The coherence model says each volume is live."
        );
        // A phrase is one term: the snippet goes to the phrase, not the first "model".
        let s = snippet(&text, &["coherence model"], 40).unwrap();
        assert!(s.contains("coherence model"), "{s}");
        // Separate words: the place holding both beats the first single one.
        let s = snippet(&text, &["model", "volume"], 60).unwrap();
        assert!(s.contains("volume") && s.contains("coherence"), "{s}");
    }
}
