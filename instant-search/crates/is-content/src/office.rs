//! Text from Office Open XML (DOCX, XLSX, PPTX) and OpenDocument (ODT, ODS,
//! ODP) files: both are ZIP archives of XML. Read in process, with caps on
//! how much is unpacked, so a crafted archive (a "zip bomb") cannot exhaust
//! memory.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;

/// Most bytes unpacked from one XML part.
const MAX_PART_BYTES: u64 = 64 * 1024 * 1024;
/// Most bytes unpacked from one document, all parts together.
const MAX_TOTAL_BYTES: u64 = 128 * 1024 * 1024;
/// Most parts read from one document (slides, sheets, headers...).
const MAX_PARTS: usize = 2_000;

/// Extensions handled here, lower case.
pub const EXTENSIONS: &[&str] = &["docx", "xlsx", "pptx", "odt", "ods", "odp"];

/// Which parts of the archive hold the text, for a lower-case extension.
fn wanted(ext: &str, name: &str) -> bool {
    match ext {
        "docx" => {
            name == "word/document.xml"
                || name == "word/footnotes.xml"
                || name == "word/endnotes.xml"
                || (name.starts_with("word/header") || name.starts_with("word/footer"))
                    && name.ends_with(".xml")
        }
        // Shared strings hold the sheets' text; the sheets themselves hold
        // numbers and indexes into that table, which would only add noise.
        "xlsx" => name == "xl/sharedStrings.xml",
        "pptx" => {
            (name.starts_with("ppt/slides/slide") || name.starts_with("ppt/notesSlides/notesSlide"))
                && name.ends_with(".xml")
        }
        "odt" | "ods" | "odp" => name == "content.xml",
        _ => false,
    }
}

/// The document's text: paragraphs on their own lines. Errors for files
/// that are not readable archives (damaged, or encrypted with a password).
pub fn extract(path: &Path, ext: &str) -> io::Result<String> {
    let mut archive = zip::ZipArchive::new(File::open(path)?).map_err(io::Error::other)?;
    let mut names: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|n| wanted(ext, n))
        .map(|n| n.into_owned())
        .collect();
    // The body first (document, slides, shared strings, content), then
    // headers, footers and notes; within each, slide2 before slide10.
    let secondary = |n: &str| n.contains("header") || n.contains("footer") || n.contains("note");
    names.sort_by_key(|n| (secondary(n), n.len(), n.clone()));
    names.truncate(MAX_PARTS);

    let mut text = String::new();
    let mut budget = MAX_TOTAL_BYTES;
    for name in names {
        let part = archive.by_name(&name).map_err(io::Error::other)?;
        let mut xml = Vec::new();
        part.take(MAX_PART_BYTES.min(budget))
            .read_to_end(&mut xml)?;
        budget = budget.saturating_sub(xml.len() as u64);
        xml_text(&xml, &mut text);
        text.push('\n');
        if budget == 0 {
            break;
        }
    }
    Ok(text)
}

/// Appends the text nodes of `xml` to `out`. Text within one paragraph is
/// joined as is (Word splits a word across runs: "Invo" + "ice"); the end of
/// a paragraph, heading, line break or shared string becomes a line break,
/// and a tab a space. Malformed XML ends the part quietly with what was read.
fn xml_text(xml: &[u8], out: &mut String) {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Text(t)) => out.push_str(&t.xml10_content()),
            Ok(Event::GeneralRef(r)) => {
                // Character and predefined entities (&amp; &#233;).
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    out.push(c);
                } else if let Some(s) = predefined(&r) {
                    out.push_str(s);
                }
            }
            Ok(Event::CData(t)) => out.push_str(&t.xml10_content()),
            Ok(Event::End(e)) => separator(e.local_name().as_ref(), out),
            Ok(Event::Empty(e)) => separator(e.local_name().as_ref(), out),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
}

fn predefined(r: &quick_xml::events::BytesRef<'_>) -> Option<&'static str> {
    Some(match AsRef::<str>::as_ref(r) {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => return None,
    })
}

fn separator(local: &str, out: &mut String) {
    match local {
        "p" | "h" | "si" | "br" | "line-break" => out.push('\n'),
        "tab" | "s" => out.push(' '),
        _ => {}
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;

    use super::*;

    /// Writes a ZIP with the given (name, contents) parts.
    pub(crate) fn archive(path: &Path, parts: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, body) in parts {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("is-content-office-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn lines(text: &str) -> Vec<&str> {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect()
    }

    #[test]
    fn docx_joins_runs_and_splits_paragraphs() {
        let path = temp("a.docx");
        archive(
            &path,
            &[
                ("[Content_Types].xml", "<Types/>"),
                (
                    "word/document.xml",
                    r#"<w:document xmlns:w="x"><w:body>
                        <w:p><w:r><w:t>Invo</w:t></w:r><w:r><w:t>ice 4711</w:t></w:r></w:p>
                        <w:p><w:r><w:t>Total:</w:t></w:r><w:r><w:tab/><w:t>R&amp;D &#233;t&#233;</w:t></w:r></w:p>
                    </w:body></w:document>"#,
                ),
                (
                    "word/footer1.xml",
                    r#"<w:ftr xmlns:w="x"><w:p><w:r><w:t>Confidential</w:t></w:r></w:p></w:ftr>"#,
                ),
                (
                    "word/styles.xml",
                    r#"<w:styles xmlns:w="x"><w:t>not text</w:t></w:styles>"#,
                ),
            ],
        );
        let text = extract(&path, "docx").unwrap();
        assert_eq!(
            lines(&text),
            ["Invoice 4711", "Total: R&D été", "Confidential"]
        );
    }

    #[test]
    fn xlsx_reads_shared_strings_only() {
        let path = temp("b.xlsx");
        archive(
            &path,
            &[
                (
                    "xl/sharedStrings.xml",
                    "<sst><si><t>Budget</t></si><si><r><t>Q3 </t></r><r><t>forecast</t></r></si></sst>",
                ),
                (
                    "xl/worksheets/sheet1.xml",
                    "<worksheet><sheetData><row><c t=\"s\"><v>0</v></c></row></sheetData></worksheet>",
                ),
            ],
        );
        assert_eq!(
            lines(&extract(&path, "xlsx").unwrap()),
            ["Budget", "Q3 forecast"]
        );
    }

    #[test]
    fn pptx_reads_slides_in_order_and_notes() {
        let path = temp("c.pptx");
        let slide = |t: &str| format!("<p:sld><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sld>");
        archive(
            &path,
            &[
                ("ppt/slides/slide10.xml", &slide("ten")),
                ("ppt/slides/slide2.xml", &slide("two")),
                ("ppt/slides/slide1.xml", &slide("one")),
                ("ppt/notesSlides/notesSlide1.xml", &slide("speaker note")),
            ],
        );
        assert_eq!(
            lines(&extract(&path, "pptx").unwrap()),
            ["one", "two", "ten", "speaker note"]
        );
    }

    #[test]
    fn opendocument_reads_content() {
        let path = temp("d.odt");
        archive(
            &path,
            &[(
                "content.xml",
                "<office:document-content><text:h>Minutes</text:h><text:p>Agreed<text:s/>to ship</text:p></office:document-content>",
            )],
        );
        assert_eq!(
            lines(&extract(&path, "odt").unwrap()),
            ["Minutes", "Agreed to ship"]
        );
    }

    #[test]
    fn not_an_archive_is_an_error_and_bad_xml_keeps_what_was_read() {
        let path = temp("e.docx");
        std::fs::write(&path, "this is not a zip").unwrap();
        assert!(extract(&path, "docx").is_err());

        let path = temp("f.docx");
        archive(
            &path,
            &[(
                "word/document.xml",
                "<w:p><w:t>kept</w:t></w:p><w:p><broken",
            )],
        );
        assert_eq!(lines(&extract(&path, "docx").unwrap()), ["kept"]);
    }
}
