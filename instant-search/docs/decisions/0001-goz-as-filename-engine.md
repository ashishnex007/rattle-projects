# 0001: Use goz as the filename engine; compete on features

Date: 2026-12-20. Status: accepted.

## Context

The original plan (ASSESSMENT.md §9, Phase 2) was to write our own filename
engine: NTFS bootstrap, USN journal tracking, in-memory index, snapshots,
query engine, and a SYSTEM service (`isd`).

The Phase 1b baselines (bench/results/2026-12-20/FINDINGS.md) showed that
filename search is already fast and lean in existing tools: at 1.1 M
entries, Everything and goz both answer counts and first pages within a few
tens of milliseconds, and use 72–76 MB per million entries. The realistic
best case for a new engine is parity with Everything, after months of work.

What no existing tool offers in one place: content search, apps and
settings beside files, and structured queries such as "large videos older
than 6 months". That is where InstantSearch can be useful.

## Decision

- **goz provides filename search.** It is MIT-licensed, Windows-native,
  Everything-compatible in syntax, keeps its index current through the USN
  journal, and states its coherence per volume (live / rescanning / offline).
- InstantSearch talks to `gozd` over its named-pipe protocol, using
  `goz-core`'s protocol codec and `goz-winfs`'s pipe trust check, pinned to
  a release tag (`v0.7.2`). goz is not on crates.io, so these are git
  dependencies, allowed by name in `deny.toml`.
- Our own code goes into what goz lacks: the launcher UI, apps and settings
  providers, the structured query layer, and content search (Tantivy, run as
  the user).
- goz's main gap, no index on disk (a 10 s restart at 1.1 M entries against
  Everything's 1 s), is to be solved **upstream** if the maintainer agrees,
  not in a fork. Until then it is a known limitation.

## Consequences

- The planned SYSTEM service `isd` (crate `is-service`) is dropped; `gozd`
  fills that role. `is-winfs` stays for our own Win32 needs.
- Users must install goz's service (`gozd install`, one UAC prompt). goz
  indexes every fixed NTFS volume and enlarges its USN journal; the installer
  must say so.
- Our filename features are limited to what goz's protocol offers. Its
  `Hello` reply lists optional features; the client must check them.
- A goz release can change the protocol. We pin the tag and upgrade on
  purpose, running the client's integration tests against the new `gozd`.
- If goz is abandoned or cannot take a needed change, the fallback is a fork
  (MIT allows it) or the original own-engine plan.
- Rattle's planned role (verifying risky parsers) shrinks: the parsers it was
  meant to cover are now goz's. Rattle candidates move to our own code: the
  structured query parser and the content index's file handling.
