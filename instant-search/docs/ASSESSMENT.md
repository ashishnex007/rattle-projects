# InstantSearch: feasibility and architecture assessment

Written 2026-12-20. This is the Phase 1 deliverable: research, architecture,
plan. No code has been written and **no measurements have been taken yet**.
Every performance number below comes from the projects' own documentation,
measured by their authors on their own hardware. Treat those numbers as claims
to check, not baselines.

> **Updated 2026-12-20, after the Phase 1b baselines.** Two things below are
> superseded:
> - **The own filename engine (§4.1 `isd`, §9 Phase 2) is replaced by goz**,
>   used through its pipe protocol. Our work goes into features. See
>   [decisions/0001](decisions/0001-goz-as-filename-engine.md).
> - **The provisional targets in §7.3 are replaced** by the measured bars in
>   [bench/results/2026-12-20/FINDINGS.md](../bench/results/2026-12-20/FINDINGS.md).
>
> The research (§2, §3), the rest of the architecture, the benchmark plan and
> the risks still stand.

Contents:

1. [Summary and recommendation](#1-summary-and-recommendation)
2. [The existing projects](#2-the-existing-projects)
3. [How they index, compared](#3-how-they-index-compared)
4. [Proposed architecture](#4-proposed-architecture)
5. [Component boundaries](#5-component-boundaries)
6. [Technology stack](#6-technology-stack)
7. [Benchmark plan](#7-benchmark-plan)
8. [Rattle strategy](#8-rattle-strategy)
9. [Roadmap](#9-roadmap)
10. [Risks and unknowns](#10-risks-and-unknowns)
11. [MVP definition](#11-mvp-definition)

Appendix: [what to borrow, and from where](#appendix-a-what-to-borrow-and-from-where) ·
[sources](#appendix-b-sources)

---

## 1. Summary and recommendation

**Feasible: yes.** Every hard piece of this project already exists in working
open-source Rust code:

- reading the NTFS file table
- following the USN change journal
- compact in-memory name indexes
- Everything-compatible queries
- launcher-style ranking

The engineering risk is not "can it be done" but "can it be done *correctly*
across every edge case NTFS throws at it". Hard links, journal wrap, renames,
dismounts and ReFS volumes are all on that list.

**Be clear-eyed about where the value is.** Filename search speed is close to
solved:

- Everything answers in tens of milliseconds.
- goz claims 3–9× faster than Everything 1.5 on its author's machine.
- Heimdall claims 3–11 ms over 3.77 M files.

Another engine that is 20% faster than goz will not make anyone switch.
InstantSearch can be meaningfully better in five places:

1. **Fast restart.** goz rebuilds its whole index on every start (30–32 s on
   4.85 M files). Persisting a snapshot and replaying the journal turns that
   into seconds (Heimdall does this).
2. **One box for everything.** Files, apps, settings, bookmarks and history,
   ranked together. Everything and goz are file-only. Heimdall is a launcher,
   but its file filters appear to apply only to the top few hundred
   name-ranked candidates (see §2.5).
3. **Exhaustive structured queries.** `large videos older than 6 months` must
   return *every* match, not the first few hundred, and must run in
   milliseconds. That needs size and date columns for every entry.
4. **Content search that never blocks filename search.** It must also respect
   file permissions; Everything and goz do not index contents at all.
5. **Verified correctness of the risky parts.** Snapshot loading, journal
   record parsing and the query parser all handle untrusted bytes. That is
   where Rattle earns its place (§8).

**Recommendation: build our own engine, but do not invent its design from
scratch.** Use goz's and Heimdall's designs, both MIT-licensed, as the starting
point. Use goz and Everything as differential-test oracles and as benchmark
opponents. Write new code where a requirement is not met:

- persistence and journal catch-up
- exhaustive metadata columns
- the unified multi-source result model
- a non-admin mode

Do not copy code from FindCraft: it is GPL-3.0. Its design notes, especially
its cache validation rules, are fair to learn from.

**Reuse instead of writing:** full-text content indexing should use Tantivy
(as glintindex does), not a hand-written inverted index. A custom index
structure pays off for filenames, where the data shape is very specific
(millions of short strings in a tree). It does not pay off for document text,
where Tantivy is mature.

---

## 2. The existing projects

All five repositories were cloned and read on 2026-12-20 (commits listed in
[Appendix B](#appendix-b-sources)). Line counts are Rust only.

### 2.1 goz (mustafaahci/goz): MIT, 68k lines, 727 tests

A Windows-only Everything alternative: a SYSTEM service (`gozd`) plus a CLI
(`goz`) that is a drop-in replacement for Everything's `es.exe`. Its desktop
app lives in a separate repository.

| | |
|---|---|
| Bootstrap | `FSCTL_QUERY_FILE_LAYOUT`: one bulk pass gives each file's attributes, size, last-write time and *every* hard-link name with its parent. Falls back to `FSCTL_ENUM_USN_DATA` for files a stopped pass missed. |
| Live updates | USN journal tail on one thread per volume. Polls with a short sleep, under 100 ms to freshness. Sizes the journal to the volume. Picks up new volumes every 30 s. |
| Index | Interned names (only ~31% of real filenames are unique), a 4-byte name id per entry, paths rebuilt from parent ids. A folded arena (case and accents) with one copy of each distinct name. Child chains, so a folder-scoped search costs the folder, not the disk. About 57 bytes per entry. |
| Persistence | **None.** Every start re-reads every volume: 30–32 s before results are complete on 4.85 M entries, against Everything's 3 s. |
| Queries | Everything 1.5 syntax (boolean operators, wildcards, `regex:`, `size:`, `dm:`, `ext:`, `parent:`, `ancestor:`). Checked against a live Everything with golden tests. |
| Content | `content:` is evaluated by the *client*, which opens the files at query time. The service never opens a file. |
| Claimed numbers | Committed memory 494 MB idle on 4.85 M entries (Everything 1.5: 400 MB). `*.dll` in 56 ms against Everything's 376 ms. Includes process spawn; author's Ryzen 7 7800X3D. |

**Strengths.**

- The coherence model is the most important idea in all five projects. A
  volume is always in one of three states: provably **in sync**,
  **rescanning**, or **offline**. Results are flagged incomplete otherwise.
  There is never a silent fourth state.
- Live hard-link reconciliation, which Everything 1.4 does not have.
- The query engine is careful: linear-time regex, budgets, nesting caps.
- The split between `goz-winfs` (unsafe Win32, never parses) and `goz-core`
  (pure parsers, any OS) is exactly the separation the brief asks for.

**Limitations.**

- No on-disk index.
- Fixed NTFS volumes only.
- No apps, settings or launcher features.
- Higher committed memory than Everything.
- 68k lines is a lot to understand. The query engine alone is 9.3k.

### 2.2 Heimdall (Kryzern/Heimdall): MIT, 10k lines

A launcher in the style of Flow Launcher and Raycast. It covers apps, files,
settings, open windows, a calculator, web search and notes. It ships as two
native executables totalling under 2 MB, with a custom Direct3D "glass" UI.

| | |
|---|---|
| Bootstrap | `FSCTL_ENUM_USN_DATA`, with the record range split across threads, each thread on its own volume handle. A directory walk when not elevated. |
| Live updates | USN journal tail in a SYSTEM service (`heimdall-indexer`). |
| Index | 16-byte entries plus a NUL-delimited name arena with a case-folded twin at the same offsets. Paths are rebuilt only for rows that reach the screen. |
| Persistence | **A snapshot of the raw arrays plus `journal_id` and `next_usn`.** A restart reads the snapshot and catches up on the journal. |
| Search | A SIMD `memmem` prefilter over the folded arena, then a cheap name score (prefix, word boundary, whole name, length), then path scoring for the best few hundred (user folders up, caches down). As the user types `rep` → `repo`, it filters the previous candidates instead of rescanning. |
| IPC | Message-mode named pipe, a tiny binary protocol. |
| Claimed numbers | 3.77 M files, four drives: `report` 4.1 ms against Everything's 13.8 ms. Not like for like, as its README admits: Everything's time includes IPC and a name sort. |

**Strengths.** It has the right restart model and the best ranking for a
launcher. It also proves a native Windows UI can be tiny.

**Limitations.**

- USN enumeration carries no sizes or dates (§3), and metadata filters are
  applied after the candidate pool is cut. So `size:>1gb` is probably not
  exhaustive. This is inferred from its search module's doc comment, not
  tested.
- Small test surface.

### 2.3 FindCraft / "Anything" (PierrunoYT/FindCraft): GPL-3.0, 12.7k lines

An Everything-style app for Windows, macOS and Linux, with an egui UI.

| | |
|---|---|
| Bootstrap | **A raw read of `$MFT`**: decodes the data runs of record 0, reads in 4 MB chunks, applies update-sequence fixups, and parses `$STANDARD_INFORMATION`, `$FILE_NAME` and `$DATA`. It handles `$ATTRIBUTE_LIST` for a fragmented MFT. On any inconsistency it fails closed to a parallel directory walk. The elevated part is a short-lived helper process started on demand over an ACL-checked named pipe; the main window never runs elevated. |
| Live updates | **None.** It loads a cache, then rebuilds when the cache is older than `max_age`. Results go stale between rebuilds. |
| Index | Fixed-size entries plus two name arenas. Four sort orders (name, path, size, date) precomputed with a parallel merge sort, so results come out already sorted. Folder sizes are propagated up. |
| Persistence | A cache per drive, written atomically (staging file, fsync, rename), and **validated exhaustively on load**: bounds, a parent chain that reaches the root with no cycles, sort orders that are real permutations, no leftover bytes. |
| Claimed numbers | 13 M files on 7 drives, ~1.6 GB RAM. A 4.2 M-entry folder scan in 18.7 s; loading that drive from cache in 0.35 s; typical search 7–90 ms. |

**Strengths.**

- The most careful MFT parser and the best cache validation rules of the five.
- The cleanest privilege model: elevation only for the read, nothing
  elevated left running.

**Limitations.**

- No incremental updates, which fails the brief's requirement C on its own.
- GPL-3.0: we cannot reuse its code in a permissively licensed product.

### 2.4 tpt-finder (tpt-solutions/tpt-finder): MIT or Apache-2.0, 8k lines Rust + 1.9k TypeScript

A Tauri app (webview UI) for Windows and Linux, with an optional Ollama
"semantic" layer.

| | |
|---|---|
| Bootstrap | A directory walk. No MFT read. |
| Live updates | USN journal tail on Windows, `inotify` on Linux. |
| Index | `Vec<FileEntry>` plus a `HashMap` from full path to id, a map from lowercase name to ids, and sorted names. **About 260–300 bytes per entry**, because full path strings are stored. |
| Persistence | A bincode blob with USN resume points. A cold start at 10 M entries takes ~22 s. |
| Search | A linear scan and score. A broad substring query takes 286 ms at 1 M entries and **5.9 s at 10 M**, by its own benchmark. |
| Content | SQLite FTS5 in WAL mode. About 522 files/s for 10 KB text files, after a 9× fix from switching the journal mode. |

**Value to us:**

- A counter-example: storing full paths and scanning linearly gives roughly 4×
  the memory of goz and seconds-long queries at scale.
- Two useful lessons from its content pipeline. Extraction throughput, not
  index writes, is the bottleneck. SQLite needs WAL plus `synchronous=NORMAL`.

### 2.5 glintindex (riccione/glintindex): Apache-2.0, 22k lines

A **content** search engine with a CLI and an egui GUI. It crawls configured
folders with `walkdir` and watches them with `notify`.

| | |
|---|---|
| Index | Tantivy for text, SQLite for file metadata. |
| Formats | 27+: source code, markup, PDF, DOC, DOCX, XLSX, PPTX, RTF, ODT. Each parser sits behind a Cargo feature. |
| Fuzzy | Tantivy fuzzy queries. Typo tolerance is switched off for short tokens: one edit is too large a share of a 3–4 letter word. |
| Quality | Criterion benchmarks with seeded synthetic datasets, plus a fuzz target. |

**Value to us:** a working reference for Phase 4. It shows how to use Tantivy,
which parsers exist, the short-token fuzzy rule, and how to structure the
benchmarks. It is not a filename engine, and nothing in it touches NTFS.

### 2.6 Voidtools Everything (the reference product)

- Freeware, closed source.
- Indexes names only, not contents. It has a slow `content:` search.
- Needs administrator rights or its service for NTFS indexing.
- Kept current by the USN journal, including changes made while it was not
  running.
- FAT, exFAT and network drives are indexed as folder indexes.
- Vendor claims: about 1 minute and 100 MB of RAM per 1 M files. Hardware is
  unspecified and the numbers are probably old; goz measured 400 MB for
  4.85 M files with sizes and dates on.

The bar we must clear: it is fast, familiar, and its syntax is muscle memory
for power users.

---

## 3. How they index, compared

### 3.1 Four ways to build the initial index

| Method | Used by | Admin | Gives | Speed | Risk |
|---|---|---|---|---|---|
| **Raw `$MFT` read** (open `\\.\C:`, parse records) | FindCraft | yes | Everything: names, all hard links, size, timestamps, attributes | Fastest; large sequential reads | Highest. We parse an undocumented on-disk format from a live, changing volume: fixups, attribute lists, fragmentation, torn records. |
| **`FSCTL_QUERY_FILE_LAYOUT`** | goz | yes | Names, all hard links, parent, size, last-write time, attributes | Fast; bulk ioctl | Medium. The kernel parses for us. Microsoft's reference page returned 404 when fetched, so the minimum Windows version and exact output must be confirmed by experiment. goz uses it on Windows 10 and 11. |
| **`FSCTL_ENUM_USN_DATA`** | Heimdall, goz (fallback) | yes | Name, parent, attributes per record. **No size, no timestamps** | Fast; parallel across record ranges | Low parsing risk. Sizes and dates need a second pass (a stat per file, which is slow) or are skipped (filters are then not exhaustive). |
| **Directory walk** | FindCraft, tpt-finder, Heimdall (fallback) | no | Everything the listing returns | Slowest: 18.7 s for 4.2 M entries (FindCraft) | Low. ACL-limited, so it misses folders the user cannot read. |

**Decision:**

1. **Primary method:** `FSCTL_QUERY_FILE_LAYOUT`. It gives complete metadata
   without us parsing raw MFT records.
2. **Fallback:** `FSCTL_ENUM_USN_DATA`, with sizes and dates filled in
   lazily.
3. **Non-admin mode:** a directory walk.
4. **Raw `$MFT` reading:** an *experiment*, adopted only if measurements show
   a clear speed win over FILE_LAYOUT on the 1 M-file dataset. Parsing raw
   records is exactly where silent corruption hides.

### 3.2 Keeping the index current

| | goz | Heimdall | tpt-finder | FindCraft | glintindex |
|---|---|---|---|---|---|
| Mechanism | USN tail | USN tail | USN tail / inotify | periodic full rebuild | `notify` (ReadDirectoryChangesW) |
| Survives restart without rescanning | no | **yes** (snapshot + journal ID + next USN) | yes (bincode + USN checkpoint) | cache only, then rebuild | Tantivy on disk |
| Detects missed changes | **yes**, three explicit states | partly (snapshot version bump) | not documented | n/a | no |
| Hard links reconciled live | **yes** | yes (`FindFirstFileNameW`) | no | n/a | no |

Two Microsoft facts shape this:

- All change-journal operations require Administrators membership.
- A new `UsnJournalID` means old USNs are unusable. If the saved ID differs,
  or the saved USN is older than the journal's first record (the journal
  wrapped), changes were lost, and the only correct response is a rescan.

### 3.3 In-memory layout

| | Bytes/entry (as each project reports it) | Paths stored? | Name dedup | Case folding |
|---|---|---|---|---|
| goz | ~57 for the index structures; ~100 committed for the whole process | no (parent ids) | **yes** (interned) | precomputed, case and accents |
| Heimdall | 16 + name bytes ×2 | no | no | ASCII twin arena |
| FindCraft | fixed struct + 2 arenas; ~123 for the whole process (1.6 GB / 13 M) | no | no | lowercase arena |
| tpt-finder | 260–300 | **yes** | no | lowercase map |
| Everything (vendor) | ~100 per file at 1 M | not public | not public | not public |

Lesson: never store full paths. Intern names. Keep a precomputed folded arena
that `memchr::memmem` can scan with SIMD.

---

## 4. Proposed architecture

### 4.1 Processes

```
 ┌──────────────────────── user session (unelevated) ────────────────────────┐
 │                                                                            │
 │  isui.exe  (UI: hotkey, popup, results, previews, actions, tray)           │
 │    │   ├── user-context providers: apps, settings, bookmarks,              │
 │    │   │   browser history, recent files, frecency/history                 │
 │    │   └── merges + ranks results from all providers                       │
 │    │                                                                       │
 │    │ named pipe (binary protocol, versioned)        is.exe (CLI) ──┐       │
 │    │                                                               │       │
 │  iscontent.exe  (content extraction + Tantivy index; runs AS THE USER,     │
 │    │             low CPU/IO priority, idle-only, killable)                 │
 │    │ named pipe: subscribes to change feed, answers content queries        │
 └────┼───────────────────────────────────────────────────────────────┼───────┘
      │                                                               │
 ┌────▼──────────────────────── LocalSystem service ──────────────────▼───────┐
 │  isd.exe  (filename engine)                                                │
 │   volume supervisor ─ bootstrap (FILE_LAYOUT → ENUM_USN → walk)            │
 │                     ─ journal tail per volume                              │
 │                     ─ coherence state per volume (in sync/rescanning/off)  │
 │   index store (per volume, in memory)                                      │
 │   snapshot writer/loader (validated)                                       │
 │   query executor (parallel, budgeted, cancellable)                         │
 │   change feed (for iscontent)                                              │
 └────────────────────────────────────────────────────────────────────────────┘
```

Why this shape:

- **The filename engine must be elevated**, because journal access needs
  admin. **Nothing else should be.** goz, Heimdall and Everything all use an
  elevated service plus an unelevated client. FindCraft's on-demand helper
  cannot follow the journal continuously.
- **Content extraction runs as the user, not as SYSTEM.** This has two
  consequences. It can only read files the user can read, so permissions are
  respected for free. And document parsers, which are a classic attack surface
  for hostile PDFs, never run with SYSTEM rights. It is also a separate
  process, so a parser crash or hang cannot take down filename search. That
  meets the brief's "content indexing must not block filename search" by
  construction.
- **Per-user data stays in the user's process.** Browser history, bookmarks,
  recent files and Start-menu apps are per-user data, and a SYSTEM service
  has no business reading them.
- **The CLI and the UI are equal clients of the same protocol.** That keeps
  the engine testable without a UI, and keeps the UI replaceable.

### 4.2 The filename index (per volume)

A struct of arrays indexed by a dense `u32` entry id:

| Column | Width | Notes |
|---|---|---|
| `frn` (record number + sequence) | 8 | maps journal records to entries; a sequence mismatch means the record was reused |
| `parent` | 4 | entry id; the root is 0 |
| `name_id` | 4 | into the interned name table |
| `flags` | 2 | directory, hidden, system, reparse point, … |
| `size` | 8 | folders: propagated total (optional) |
| `mtime` | 8 | FILETIME |
| optional `ctime`, `atime` | 8 each | off by default, as in goz |
| child chain (`first_child`, `next_sibling`) | 8 | fast folder-scoped queries |

Plus the name table:

- a folded arena (NUL-delimited, case and accents folded) and an original
  arena;
- a name → entries chain;
- a sorted order of distinct names for name-sorted results;
- tombstones with periodic compaction, done off the query path.

Estimated size: **about 50–60 bytes per entry plus name bytes / dedup**.
That suggests roughly 60–80 MB per 1 M files. This is an estimate to confirm
in Phase 2, not a measurement.

### 4.3 Persistence and crash recovery

**The USN journal is our write-ahead log.** We never need our own log:

1. Periodically, after N changes or M minutes, and on clean shutdown, write a
   snapshot per volume. It contains the raw little-endian column blocks plus
   a header: magic, format version, volume serial, `UsnJournalID`, next USN,
   entry counts and a checksum. Write it to a temp file, fsync, then rename,
   as FindCraft does. Readers always see a whole snapshot.
2. On start, load and **validate** each snapshot using FindCraft's rules:
   bounds, parent chain reaches the root, no cycles, names are single path
   components, checksum. A snapshot that fails any check is discarded, never
   trusted.
3. Query the journal. If the journal ID matches and the saved USN is at or
   after the journal's first USN, replay the journal from the saved USN, then
   mark the volume **in sync**. Otherwise serve the old snapshot marked
   **stale/rescanning** and rebuild in the background.
4. After a crash, the newest complete snapshot plus replay gives the same
   result. There is no partial state to repair.

Target: a warm start in seconds instead of goz's 30 s (numbers in §7.3).

The journal size matters: a small journal wraps during long downtime. goz
enlarges it; changing a system setting must be **opt-in and explained in the
UI**, not silent.

### 4.4 Query pipeline

```
text ─► lexer ─► parser ─► AST ─► normaliser ─► planner ─► executor ─► ranker ─► page
         │                 ▲          │            │
         │   phrase rules ─┘          │            ├─ name-level pass (memmem over distinct names)
         │   ("older than 6 months"   │            ├─ entry-level filters (size/date/attr columns)
         │    → dm:<-6mo)             │            ├─ scoped walk (child chains) for path:/parent:
                                      │            └─ fuzzy tier (only if needed, see below)
                                      └─ constant-fold per volume (c: on D: = false)
```

**Syntax.** Use Everything-compatible syntax as the core, so power users bring
their habits; goz shows it can be matched closely. On top, a
**deterministic phrase layer** maps English templates onto the same AST:

- `pdfs containing invoice` → `ext:pdf content:invoice`
- `folders larger than 5GB` → `folder: size:>5gb`

It is a table of rules, with no AI and no network. The UI shows the
interpreted query, so the user can see and correct how it was read.

**Matching tiers**, cheapest first:

1. Exact, prefix and substring: `memmem` over the folded distinct-name arena.
   Most queries end here.
2. Wildcard and regex: linear-time automata (`regex`), with goz-style budgets.
3. Fuzzy and typo tolerance: two candidate techniques. Subsequence scoring
   (fzf-style) over the ~1 M distinct names, or a trigram index on distinct
   names with edit-distance checking. **Choose by benchmark in Phase 4.** As
   in glintindex, do not apply edit distance to very short tokens.

**Ranking** has two modes:

- **Everything mode**: sorted by column.
- **Launcher mode** (Heimdall's approach): apps and settings first, then
  prefix and word-boundary matches, then user folders, with caches and
  system folders pushed down, plus local frecency from the history.

---

## 5. Component boundaries

Cargo workspace layout (Rust), with the rules enforced by `cargo-deny`, as goz
does:

| Crate | Contains | May depend on | Builds on Linux? |
|---|---|---|---|
| `is-core` | Index structures, folding, snapshot format and validator, query lexer/parser/planner/executor, ranking, pure byte parsers for USN, FILE_LAYOUT and MFT records | small pure crates only (`memchr`, `regex`) | **yes**: also the Rattle comparison baseline |
| `is-proto` | Wire protocol types and framing | `is-core` types | yes |
| `is-winfs` | Thin `unsafe` Win32 layer: volume handles, ioctls, buffers. **Never interprets record contents.** | `windows-sys` only | no |
| `is-service` | `isd.exe`: volume supervisor, bootstrap, journal tail, snapshots, pipe server, service install | all of the above | no |
| `is-providers` | Apps (Start-menu `.lnk` + `shell:AppsFolder` for packaged apps), settings (`ms-settings:` table, Control Panel items), bookmarks and history (Chromium JSON/SQLite, Firefox `places.sqlite`, read from a copy because the files are locked), recent files | `is-core` | partly |
| `is-content` | `iscontent.exe`: extractors, Tantivy index, job queue with time and size limits | `is-core`, `tantivy` | yes, apart from the shell bits |
| `is-cli` | `is.exe`: CLI client, JSON output, benchmark hooks | `is-proto` | partly |
| `ui/` | The UI (see §6) | the protocol only | no |
| `bench/` | Dataset generator, workload drivers, result collection | — | partly |
| `rattle/` | Rattle experiments (separate Bazel workspace, Linux) | nothing in the Rust tree | Linux only |

Two rules carry most of the weight:

1. **`is-core` has no Windows dependency and no I/O.** Bytes go in,
   structures come out. That makes it testable on Linux, fuzzable, and the
   unit that Rattle experiments mirror.
2. **`is-winfs` never parses.** All interpretation of untrusted kernel
   buffers happens in `is-core`, where it can be fuzzed and, later, proved.

---

## 6. Technology stack

| Layer | Choice | Why | Rejected, and why |
|---|---|---|---|
| Engine, service, CLI | **Rust stable, MSVC target** | Memory safety for long-running SYSTEM code; every serious reference project uses it; `windows-sys` gives a zero-cost Win32 layer | C++: no safety benefit for this risk profile. C#: GC pauses and memory in a process holding 100s of MB of index. |
| Win32 bindings | `windows-sys` | Thin and fast to compile (goz, FindCraft) | `windows` crate: heavier, only needed for COM; allowed in `is-providers` and the UI |
| Parallelism | `std::thread` + `rayon` | Parallel scans and builds; nothing async is needed | `tokio`: a threaded pipe server is enough; avoid the dependency unless measurements argue for it |
| Substring search | `memchr::memmem` | SIMD; used by goz, Heimdall and FindCraft | hand-written SIMD, unless profiling demands it |
| Regex | `regex` | Linear time, size limits | `fancy-regex` (backtracking) |
| Unicode folding | generated tables, or `unicode-normalization` | Accent and case folding as in goz's `fold.rs` | ICU: too large |
| Filename index persistence | **custom binary snapshot** (raw arrays + validated header) | Loads at memory bandwidth; 0.35 s for a 4.2 M-entry drive in FindCraft | **SQLite**: row overhead and B-tree lookups are the wrong shape for scanning millions of names; none of the fast projects use it for this. `bincode`/serde: per-element decoding is slower than raw blocks. |
| Content index | **Tantivy** (Phase 4) | Mature inverted index, BM25, fuzzy, on-disk segments, incremental commits (glintindex) | SQLite FTS5 (tpt-finder) is the fallback: smaller, but no fuzzy matching and weaker ranking. A hand-written inverted index: no technical reason. |
| Extractors | DOCX, PPTX: `zip` + `quick-xml`; XLSX: `calamine`; PDF: evaluate `pdf-extract` against PDFium | Same set as glintindex and tpt-finder | — |
| Small state (settings, history, exclusions) | TOML / JSON files | Human-readable, no engine needed | SQLite: overkill here. It is still used *read-only* for browser history. |
| IPC | Message-mode named pipe, versioned binary protocol, ACL set explicitly, client checks the server's owner SID | goz and Heimdall pattern; local only | gRPC or HTTP: dependency weight and a needless network surface |
| UI | **Decide by a measured spike in Phase 3**: WinUI 3 (C#) vs Rust + egui | See below | Tauri / webview: ~100 MB+ and slower startup for a hotkey popup; Electron: no |

**On the UI.** My default recommendation is **WinUI 3 / C#** for the UI
process only:

- a native Windows 11 look (Mica, theming);
- strong accessibility through UI Automation;
- the easiest route to hosting **Windows preview handlers**, which give
  Office and PDF previews for free;
- the Explorer context menu (`IContextMenu`).

All of these are much harder in egui. The costs are a larger idle memory
footprint and a Windows App SDK runtime dependency.

The spike decides it with numbers. It passes if:

- hotkey to first frame takes **≤ 100 ms** from a pre-created hidden window;
- idle working set is **≤ 100 MB**;
- keystroke-to-repaint stays under one frame with 1,000 rows.

If WinUI 3 fails, use Rust + egui (FindCraft and glintindex show it works),
or a custom Win32/Direct2D UI (Heimdall).

**Toolchain gap on this machine.** Windows currently has **no Rust, no MSVC
Build Tools and no .NET SDK** (checked 2026-12-20). Rust exists only inside
WSL. Phase 2 starts by installing rustup (MSVC target) and the VS Build Tools.

---

## 7. Benchmark plan

### 7.1 Principles

- Same hardware, same datasets, same index options (sizes and dates on) for
  every contender. One contender runs at a time.
- Report the median and p95 of ≥ 10 runs after warm-ups, interleaved between
  contenders. State cold or warm cache explicitly.
- Publish raw CSVs, the hardware, Windows build, tool versions and dates.
- Measure **in process** (criterion, inside the engine) and **end to end**
  (CLI wall time). Report process spawn separately, because goz's and
  Everything's CLI numbers both include ~15–20 ms of it.
- Report memory as both **committed** (private bytes) and **resident**
  (working set), sampled every 100–500 ms. The two tell different stories:
  goz trims its working set to 7–150 MB while committing ~500 MB.
- No claim goes into a README without a row in the results table behind it.

### 7.2 Datasets

| Set | How | Purpose |
|---|---|---|
| `syn-100k`, `syn-500k`, `syn-1m` | A seeded generator writes a tree onto a **dedicated NTFS virtual disk** (VHDX made with `diskpart create vdisk` / `attach vdisk`, which works on Windows 11 Home without Hyper-V). Shape modelled on real listings: depth and fan-out distribution, ~31% unique names, a realistic mix of extensions and sizes. | Reproducible. Exercises the real MFT and journal path, not a mock. |
| `real-c` | The machine's own C: drive | Realism. Not reproducible; report entry counts. |
| `multi` | `syn-1m` + `real-c` + a second VHDX | Multiple volumes, merging across volumes |
| `churn` | A script that creates, renames, moves and deletes files on a VHDX at fixed rates (10, 100, 1,000 operations/s) | Incremental update latency and correctness |
| `content-*` | Seeded corpora of TXT, MD, source, PDF and Office files (glintindex has reusable samples), plus a real Documents folder | Content extraction and query |
| `portable-dump` | The `syn-1m` index exported to a portable binary file | Input for the Linux Rust-vs-Rattle comparisons (§8), so both sides see real name shapes |

### 7.3 Metrics and provisional targets

The targets are set from the competitors' own measurements and will be
revised once we have our own baseline.

| Metric | How measured | Provisional target |
|---|---|---|
| Initial index, 1 M files (NVMe) | service start → volume "in sync" | ≤ 8 s (goz ≈ 6 s/M by its numbers) |
| Warm start, 5 M files | service start → all volumes in sync, after a clean stop | ≤ 3 s (Everything 1.5: 3.0 s; goz: 30 s) |
| Warm start after 100k offline changes | as above | ≤ 5 s |
| Update visibility | file created → visible in a query, p95 | ≤ 250 ms (goz < 100 ms) |
| Selective substring query, 1 M | in process, p50 / p99 | ≤ 2 ms / ≤ 15 ms |
| Broad one-letter query, first page of 100, 5 M | in process | ≤ 30 ms |
| Exhaustive metadata query (`size:>1gb dm:<-6mo`), 5 M | in process | ≤ 50 ms |
| Fuzzy query, 1 M | in process, p95 | ≤ 50 ms |
| Concurrent throughput | 8 clients, mixed queries | ≥ 500 queries/s, no p99 regression > 2× |
| Committed RAM, idle | per 1 M entries | ≤ 100 MB |
| Idle CPU | service, no file activity | ~0% (no polling hot loops) |
| Snapshot size | per 1 M entries | ≤ 60 MB |
| UI hotkey → frame | high-speed screen capture or ETW timestamps | ≤ 100 ms |

### 7.4 Contenders

| Contender | Driven by | Notes |
|---|---|---|
| Everything 1.4 and 1.5 beta | `es.exe` (CLI), Everything SDK (in process) | 1.5 has different hard-link behaviour; test both |
| goz | `goz.exe` | Same `es`-style flags make like-for-like scripting easy |
| Heimdall | `heimdall-bench` (ships with it) | Ranked, not sorted: compare separately |
| Windows Search | Windows Search OLE DB (`SystemIndex` SQL) | **Not comparable** for whole-disk name search, because it indexes only configured locations. Compare on a configured folder, and for content queries. |
| tpt-finder, FindCraft | their benches | Optional; their numbers already show the trade-offs |

### 7.5 Correctness benchmarks (just as important)

- **Differential testing**: for a large set of random queries on the same
  dataset, compare our result sets with goz and Everything, the way the
  provenjson differential test compared against Python's `json`. Every
  difference is a bug in us, a bug in them, or a documented difference in
  meaning.
- **Ground-truth check**: after a churn run, compare the index with a fresh
  full walk. They must match exactly.
- **Crash test**: kill `isd.exe` (`taskkill /f`) at random points during churn,
  restart, and confirm it reaches "in sync" with a matching ground truth. A
  hard power-off test needs a VM. Windows 11 Home has no Hyper-V, so that
  means VirtualBox or VMware, or a spare machine.
- **Journal edge cases**: delete and recreate the journal, force it to wrap
  (a tiny maximum size on a VHDX), dismount and remount, take the volume
  offline. Each must end in an explicit state, never a silent one.

---

## 8. Rattle strategy

### 8.1 Constraints, stated plainly

- Rattle builds **x86-64 Linux static binaries only**. The product is Windows.
  **Rattle code does not ship in InstantSearch**, and no WSL or Linux
  subprocess will be added to make it ship. (This is the brief's own rule,
  and it is the right one.)
- It is a research preview that its README calls **not maintained** and not
  for production. Its compiler is not itself proved.
- On this machine the compiler is built (commit `3237c14`), but **Bazel is not
  installed yet**. The provenjson Bazel files have never run. The phase-2
  Rattle names marked `(TBC)` are unconfirmed. Anything Rattle-related starts
  by clearing that gate.
- Expect Rattle to *lose* on raw speed wherever Rust uses SIMD (`memchr`).
  That is a fine result to report, not a failure.

So Rattle's job is **verification research on the risky pure algorithms of
`is-core`**, plus an honest performance comparison of identical algorithms.

### 8.2 What to port, in order of value

| # | Algorithm | Why it matters | Rattle form | What to prove |
|---|---|---|---|---|
| R1 | **Snapshot validator** | Untrusted file input. A bad snapshot is the main corruption risk across restarts. | `.rs` first (memory safety for free), then `.rt` | For every input: it never panics; *accepted ⇒* every parent chain reaches the root with no cycles, every name range is in bounds, every sort order is a permutation |
| R2 | **USN_RECORD_V2/V3 buffer walker** | Parses kernel buffers in the SYSTEM service | `.rt` with `#[total]`, `#[never_panics]` | No out-of-bounds read for any byte sequence; every yielded record lies inside the buffer |
| R3 | **Query lexer and parser** | Arbitrary user text over the pipe | `.rt` | Total; nesting and leaf limits respected; print ∘ parse round trip (provenjson already proved the same shape of property for JSON) |
| R4 | **Name folding (ASCII fast path)** and **substring search over a NUL-delimited arena** | The hottest loop. A clean Rust-vs-Rattle speed comparison. | `.rs` | A match never crosses a NUL boundary; the result equals a naive specification |
| R5 | **Offset → name-id cursor** (goz's galloping search) | Subtle index arithmetic | `.rt` | Equals linear search on sorted offsets |
| R6 | **Journal-apply model** (AnTT spec only) | The core correctness claim of the whole product | `specs/*.antt` | Applying a complete, ordered record stream to a snapshot gives the filesystem's state; a detected gap forces a rescan. This is the coherence rule, as a theorem. |

### 8.3 How to compare performance fairly

- Same machine, both inside WSL2 Ubuntu, both static **musl** binaries
  (Rattle's only output, so build Rust for `x86_64-unknown-linux-musl` too).
- Identical algorithm, written once as a reference in plain Rust *without*
  SIMD, then ported. Report Rust with `memchr` separately, as the
  "production" line.
- Identical input: the `portable-dump` of real-shaped data (§7.2).
- Report throughput, binary size, compile time, and **proof effort**: hours
  spent, and lines of proof per line of code. The last one is the most
  useful finding for the "evaluate formal verification" goal.
- WSL caveats: timings are inside a VM; `perf` counters may be missing.
  Compare only Linux against Linux, never Linux against Windows.

### 8.4 Keeping the door open, without paying for it now

The `is-core` algorithm modules take byte slices and return indices: no
allocator assumptions, no I/O, no global state. If Rattle ever gains a Windows
target or a C-ABI object output, one module could be swapped for a verified
one. Whether it could link into a Windows binary is an open question: calling
convention (SysV vs Win64), runtime and relocation model. It is listed in §10,
and is not planned work.

The verified versions are also useful *without* shipping: run them as a
**differential oracle** against the Rust versions on millions of fuzzed
inputs in CI on Linux.

---

## 9. Roadmap

Each phase ends with an exit check. "Done" means the check passes, not that
the code exists.

| Phase | Scope | Exit check |
|---|---|---|
| **0. Setup** (days) | Install Rust (MSVC) and the VS Build Tools on Windows; `git init`; workspace skeleton; CI (clippy, tests, `cargo-deny`); pick the licence (MIT/Apache recommended, compatible with goz and Heimdall) | `cargo test` green in CI on Windows and Linux |
| **1b. Baselines** (1 week) | VHDX dataset generator; install Everything and goz; benchmark harness; measure *them* | A results table for Everything and goz on `syn-100k`/`500k`/`1m`, published in `bench/results/` |
| **2. Engine MVP** (4–6 weeks) | `is-winfs` + FILE_LAYOUT bootstrap + ENUM_USN fallback + journal tail + coherence states + index store + snapshot/replay + core query subset + `is.exe` CLI | §11 engine MVP checks pass, including differential tests and the crash test |
| **3. Windows integration** (4–6 weeks) | Service install; UI spike (WinUI 3 vs egui) → decision; popup, hotkey, tray; app/settings providers; open / reveal / copy path / context menu; dark and light themes | Product MVP (§11) usable daily on this machine |
| **4. Advanced search** (6–8 weeks) | Phrase layer; fuzzy tier (benchmark both designs); exhaustive metadata filters; `iscontent.exe` with Tantivy; previews (preview handlers); bookmarks, history, recent files | Content of `Documents` searchable; filename latency unchanged while content indexing runs (measured) |
| **5. Performance and reliability** (ongoing, intensive 3–4 weeks) | Full benchmark matrix; profiling (ETW / WPA, `cargo flamegraph`); journal edge-case suite; concurrent load; memory tuning; ReFS and Dev Drive support | §7.3 targets met or revised with evidence |
| **6. Rattle** (in parallel from Phase 2, separate track) | Bazel gate → R4 → R1 → R2 → R3 → R5 → R6 | A written report: speed, binary size, proof effort, bugs found in the Rust versions |

Phase 1 is this document. Phase 1b, measuring the competitors, is broken out
because the brief asks for baselines **before** implementation.

---

## 10. Risks and unknowns

Ordered roughly by impact.

| # | Risk / unknown | Impact | Mitigation |
|---|---|---|---|
| 1 | **The value is not in raw speed.** goz and Everything are already fast; matching them is table stakes. | Product irrelevance | Put the effort into §1's five differentiators. Measure, don't assume, that we are at least comparable. |
| 2 | **Journal correctness edge cases**: rename pairs (`RENAME_OLD_NAME`/`NEW_NAME`), hard links, journal wrap or ID change, record reuse (sequence numbers), dismount, BitLocker volumes unlocked later, mount points, junction loops | Silent wrong results, the worst kind of failure | goz's explicit three-state model; ground-truth and differential tests; Rattle spec R6 |
| 3 | **Admin requirement.** The journal needs Administrators; installing a service needs UAC; some users and companies refuse. | Fewer users, or no live updates | A non-admin mode: walk plus `ReadDirectoryChangesW` on user folders. Slower and partial, but clearly labelled. |
| 4 | **ReFS / Dev Drive.** Windows 11 Dev Drives use ReFS, which is where developers (core users) keep code. Microsoft documents USN operations as supported on ReFS, but FILE_LAYOUT and enumeration on ReFS are **unverified**, and ReFS uses 128-bit file IDs (V3 records). | Missing exactly the files power users search most | Test early in Phase 2 on a ReFS VHDX; keep `frn` 128-bit-capable in the format; fall back to walk plus journal |
| 5 | **`FSCTL_QUERY_FILE_LAYOUT` documentation.** Microsoft's reference page returned 404 when fetched. | Unknown version limits or behaviour | Confirm by experiment and from goz's code; keep the ENUM_USN fallback first-class |
| 6 | **Multi-user privacy.** A SYSTEM service sees every filename and, like goz and Everything, would show them to any local user | Information disclosure on shared PCs | MVP: single-user scope, pipe ACL limited to the installing user's SID and Administrators, documented. Later: optional per-user ACL filtering (cost to measure). Content is per-user by design (§4.1). |
| 7 | **Hostile or broken documents** crash or hang parsers, or use unbounded memory (PDF especially) | Content indexer instability | Separate process, user rights, per-file time and size limits, catch panics, skip list, low priority, idle-only |
| 8 | **Content extraction throughput** is ~500 files/s (tpt-finder), so a full home folder can take hours | "Content search doesn't work" impressions | Selective by default (Documents, Desktop, chosen code folders); progress shown; filename search never waits |
| 9 | **Memory at the high end.** FindCraft's author has 13 M files; at ~100 bytes/entry that is about 1.3 GB | Too much RAM | Optional columns off by default; interning; trim the working set when idle (goz); measure |
| 10 | **UI technology.** WinUI 3 memory and cold start, Windows App SDK deployment, global hotkey clashes (Alt+Space is used by PowerToys Run / Command Palette and Heimdall) | Sluggish popup, conflicts | A measured spike with explicit pass criteria (§6); configurable hotkey; detect conflicts |
| 11 | **Rattle**: unmaintained, Linux-only, unproved compiler, Bazel not yet installed, a 6 h bootstrap if a rebuild is ever needed, unconfirmed generated names | Research track stalls | Kept off the critical path; gated on the Bazel step; scope cut to the highest-value proofs (R1, R2) if effort explodes |
| 12 | **Rattle on Windows** (calling convention, linking, runtime) | Unknown; possibly never | Not planned; interfaces kept pure so it stays possible |
| 13 | **Antivirus, SmartScreen, signing.** Unsigned SYSTEM services and new executables trigger Defender and SmartScreen warnings | Install friction | Budget for a code-signing certificate before any public release |
| 14 | **Benchmark fairness.** Everything sorts by name while launchers rank; IPC and spawn costs differ; Windows Search covers different scope | Misleading claims | §7 rules: report like-for-like only, state differences, publish raw data |
| 15 | **Licences.** FindCraft is GPL-3.0 | Licence contamination | Never copy its code; goz and Heimdall code may be reused with MIT attribution |
| 16 | **Testing limits of this machine.** Windows 11 Home has no Hyper-V or Windows Sandbox | Harder crash and power-loss testing | VHDX via diskpart for datasets; VirtualBox for power-off tests |

---

## 11. MVP definition

Two milestones, so the engine is proven before UI work begins.

### 11.1 Engine MVP (end of Phase 2)

**In scope:**

- `isd.exe` installs as a service and indexes every fixed NTFS volume using
  FILE_LAYOUT, with ENUM_USN as the fallback.
- It stays current through the USN journal and reports one of in sync,
  bootstrapping, rescanning or offline per volume.
- It writes validated snapshots and, after restart, replays the journal.
- `is.exe` CLI with: substring, prefix, wildcard, `ext:`, `size:`, `dm:`,
  `path:`/`parent:`, `folder:`/`file:`, AND / OR / NOT, sort by name, path,
  size and date; `--json` output; `--status`.

**Done when:**

1. On `syn-1m`, the result sets for 1,000 random queries match goz's (or the
   differences are explained).
2. After a 10-minute churn at 100 operations/s, the index equals a fresh walk.
3. Twenty random `taskkill /f` during churn each recover to in sync, matching
   ground truth.
4. Forced journal wrap and journal re-creation end in **rescanning**, never in
   silently wrong results.
5. Warm start, query latency and memory are measured and published against
   Everything and goz, whatever the numbers say.

**Out of scope:** UI, apps, fuzzy matching, content, the phrase layer, ReFS,
non-admin mode.

### 11.2 Product MVP (end of Phase 3)

**In scope:**

- A global hotkey opens a popup in ≤ 100 ms.
- Results as you type across files, installed apps (Win32 and packaged) and
  Windows settings, with launcher ranking.
- Keyboard navigation.
- Actions: open, run as administrator, open containing folder, copy path,
  Explorer context menu.
- Recent search history.
- Exclusion list.
- Light and dark themes.
- A tray icon.

**Done when:** it is the only launcher used on this machine for two weeks,
with every miss or wrong result logged as a bug.

---

## Appendix A: what to borrow, and from where

| Need | Best existing answer | Licence | Plan |
|---|---|---|---|
| Coherence states, hard-link reconciliation | goz `DESIGN.md`, `tail.rs` | MIT | Adopt the design; reuse code with attribution where it fits |
| FILE_LAYOUT bootstrap | goz `layout/`, `bootstrap.rs` | MIT | Adopt |
| Name interning, folded arena, gallop cursor, child chains | goz `index/` | MIT | Adopt the design; re-implement around our columns |
| Everything query syntax and its edge cases | goz `query/lex.rs`, `parse.rs`, golden tests | MIT | Use the golden tests as our test fixtures (with attribution); write a smaller parser |
| Snapshot + journal-ID catch-up | Heimdall `snapshot.rs` | MIT | Adopt the idea; extend with validation |
| Snapshot validation rules | FindCraft `docs/architecture.md` | GPL-3.0 | Learn from the *documentation* only; write our own code |
| Raw MFT parsing details (fixups, attribute lists) | FindCraft `mft.rs` | GPL-3.0 | Reference reading only, if we ever do the raw-MFT experiment |
| Launcher ranking, type-ahead refinement | Heimdall `search.rs` | MIT | Adopt the design |
| App, settings and system-action providers | Heimdall `apps.rs`, `sources.rs` | MIT | Adopt the design |
| Content extraction + Tantivy | glintindex `parser/`, `index/` | Apache-2.0 | Adopt the design; reuse with attribution |
| SQLite tuning for content-job bookkeeping | tpt-finder `benchmarks.md` | MIT/Apache | Note the WAL + `synchronous=NORMAL` lesson |
| What not to do with the index layout | tpt-finder `index/store.rs` | — | Avoid storing full paths and linear scoring |

## Appendix B: sources

Repositories (shallow clones read on 2026-12-20):

| Repository | Commit | Date |
|---|---|---|
| https://github.com/mustafaahci/goz | `989c1d6` | 2026-12-15 |
| https://github.com/Kryzern/Heimdall | `5062ccf` | 2026-12-11 |
| https://github.com/PierrunoYT/FindCraft | `ff68e8c` | 2026-12-18 |
| https://github.com/tpt-solutions/tpt-finder | `e468cee` | 2026-09-27 |
| https://github.com/riccione/glintindex | `b326b92` | 2026-12-19 |

Documentation:

- Microsoft, Change Journals and its child pages:
  https://learn.microsoft.com/en-us/windows/win32/fileio/change-journals
- Microsoft, Master File Table:
  https://learn.microsoft.com/en-us/windows/win32/devnotes/master-file-table
- Microsoft, `FSCTL_QUERY_FILE_LAYOUT` reference: returned **404** on
  2026-12-20; unverified.
- Voidtools: https://www.voidtools.com/ and https://www.voidtools.com/faq/
- Local: `RATTLE_SETUP.md` (Rattle installation state on this machine)
