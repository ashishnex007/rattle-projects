//! The thin `unsafe` Win32 layer: volume handles, `DeviceIoControl` calls
//! (FILE_LAYOUT, USN enumeration, journal reads), and the buffers they fill.
//!
//! Rules (docs/ASSESSMENT.md §5):
//! - This is the only crate allowed `unsafe`. Every `unsafe` block carries a
//!   `// SAFETY:` comment (enforced by clippy).
//! - It never interprets record contents. It hands raw bytes to `is-core`,
//!   whose parsers can be tested, fuzzed and proved on any OS.
//! - It depends on nothing else in the workspace (enforced by cargo-deny).
//!
//! The crate is empty on other operating systems.
#![cfg(windows)]
