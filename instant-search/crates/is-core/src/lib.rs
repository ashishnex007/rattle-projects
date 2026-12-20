//! The portable core of the InstantSearch engine.
//!
//! This crate will hold the index structures, name folding, the snapshot
//! format and its validator, the query lexer, parser, planner and executor,
//! ranking, and pure byte parsers for USN, FILE_LAYOUT and MFT records.
//!
//! Rules (docs/ASSESSMENT.md §5):
//! - No I/O and no Windows dependency: bytes in, structures out. It builds
//!   and tests on Linux, which also makes it the baseline for the Rattle
//!   comparisons.
//! - No `unsafe` (forbidden by the workspace lints).
//! - All interpretation of untrusted buffers (kernel output, snapshot files,
//!   query text) happens here, where it can be fuzzed and later proved.

pub mod matcher;
