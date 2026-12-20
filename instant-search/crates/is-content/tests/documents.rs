//! Documents end to end, with the real `is-extract` worker: PDF text, a
//! damaged PDF, a worker that hangs, and an index over PDF and Office files.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use is_content::ContentIndex;
use is_content::extract::{Extractor, Skip};
use is_content::pdf::Pdfs;

const WORKER: &str = env!("CARGO_BIN_EXE_is-extract");

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Scratch {
        let p = std::env::temp_dir().join(format!("is-content-docs-{name}-{}", std::process::id()));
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

/// A one-page PDF showing `text` in Helvetica, with a correct xref table.
fn pdf(path: &Path, text: &str) {
    let stream = format!("BT /F1 24 Tf 72 720 Td ({text}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    fs::write(path, out).unwrap();
}

/// A minimal DOCX with one paragraph.
fn docx(path: &Path, text: &str) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    write!(zip, r#"<w:document xmlns:w="x"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>"#)
        .unwrap();
    zip.finish().unwrap();
}

fn extractor() -> Extractor {
    Extractor::with_pdfs(Pdfs::with_worker(
        PathBuf::from(WORKER),
        Duration::from_secs(20),
        Vec::new(),
    ))
}

#[test]
fn pdf_text_comes_through_the_worker() {
    let dir = Scratch::new("pdf");
    let path = dir.0.join("hello.pdf");
    pdf(&path, "Hello InstantSearch 4711");
    let text = extractor().extract(&path).unwrap().unwrap();
    let words: Vec<&str> = text.split_whitespace().collect();
    assert_eq!(words, ["Hello", "InstantSearch", "4711"], "{text:?}");
}

#[test]
fn a_damaged_pdf_is_skipped_and_the_next_one_still_works() {
    let dir = Scratch::new("damaged");
    let bad = dir.0.join("bad.pdf");
    fs::write(&bad, b"%PDF-1.4\nthis is not a real pdf\n%%EOF").unwrap();
    let good = dir.0.join("good.pdf");
    pdf(&good, "still working");

    let mut x = extractor();
    assert!(matches!(x.extract(&bad).unwrap(), Err(Skip::Unreadable(_))));
    assert!(x.extract(&good).unwrap().unwrap().contains("working"));
}

#[test]
fn a_hanging_worker_is_killed_and_the_file_skipped() {
    let dir = Scratch::new("hang");
    let path = dir.0.join("slow.pdf");
    pdf(&path, "never read");
    let env = vec![(
        OsString::from("IS_EXTRACT_SIMULATE_HANG"),
        OsString::from("1"),
    )];
    let mut x = Extractor::with_pdfs(Pdfs::with_worker(
        PathBuf::from(WORKER),
        Duration::from_secs(1),
        env,
    ));

    let started = Instant::now();
    match x.extract(&path).unwrap() {
        Err(Skip::Unreadable(why)) => assert!(why.contains("no answer"), "{why}"),
        other => panic!("expected a timeout, got {other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "took {:?}",
        started.elapsed()
    );
    // A fresh worker is started for the next file (it hangs too, here).
    assert!(matches!(
        x.extract(&path).unwrap(),
        Err(Skip::Unreadable(_))
    ));
}

#[test]
fn the_index_reads_pdf_office_and_text_and_skips_none_twice() {
    let data = Scratch::new("index-data");
    let store = Scratch::new("index-store");
    pdf(&data.0.join("invoice.pdf"), "Invoice 4711 quarterly");
    docx(
        &data.0.join("minutes.docx"),
        "Minutes of the quarterly review",
    );
    fs::write(data.0.join("notes.txt"), "quarterly notes").unwrap();
    fs::write(data.0.join("broken.pdf"), b"not a pdf at all").unwrap();

    let idx = ContentIndex::open(&store.0).unwrap();
    idx.add_root(&data.0).unwrap();
    let mut x = extractor();
    let r = idx.refresh_using(&mut x).unwrap();
    assert_eq!((r.added, r.skipped), (3, 1), "{r:?}");
    assert_eq!(r.unreadable.len(), 1, "{r:?}");

    let mut found: Vec<String> = idx
        .search("quarterly", 10)
        .unwrap()
        .iter()
        .map(|h| {
            Path::new(&h.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    found.sort();
    assert_eq!(found, ["invoice.pdf", "minutes.docx", "notes.txt"]);

    // The broken PDF is remembered, so an unchanged one is not read again.
    let again = idx.refresh_using(&mut x).unwrap();
    assert_eq!(
        (again.unchanged, again.skipped, again.unreadable.len()),
        (4, 0, 0),
        "{again:?}"
    );
}
