//! `is-extract`: the PDF worker (see `is_content::pdf`). Reads one path per
//! line on stdin and answers each with the PDF's text or an error, until
//! stdin closes. A parser panic is caught and reported as an error; a hang
//! or crash is handled by the parent, which kills and restarts this process.
//!
//! `IS_EXTRACT_SIMULATE_HANG=1` makes it never answer (tests of the timeout).

use std::io::{self, BufRead};

fn main() -> io::Result<()> {
    let hang = std::env::var_os("IS_EXTRACT_SIMULATE_HANG").is_some();
    // pdf-extract reports some problems by panicking; keep those quiet (the
    // message goes back as the error) rather than on stderr.
    std::panic::set_hook(Box::new(|_| {}));
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let path = line?;
        if hang {
            std::thread::park();
        }
        let result = std::panic::catch_unwind(|| pdf_extract::extract_text(&path));
        match result {
            Ok(Ok(text)) => is_content::pdf::write_reply(&mut out, Ok(&text))?,
            Ok(Err(e)) => is_content::pdf::write_reply(&mut out, Err(&e.to_string()))?,
            Err(_) => {
                is_content::pdf::write_reply(&mut out, Err("the PDF parser failed on this file"))?
            }
        }
    }
    Ok(())
}
