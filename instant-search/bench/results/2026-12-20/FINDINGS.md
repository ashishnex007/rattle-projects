# Phase 1b findings (2026-12-20)

What the baseline numbers in [README.md](README.md) say, and what they
change in the plan. The README is generated from the JSON files; this file
is written by hand.

Machine: Ryzen 5 5600H (6 cores), 23 GB RAM, NVMe, Windows 11 Home 26300.
Everything 1.5.0.1424 (portable, indexing only the benchmark volume) and
goz 0.7.2 (also indexing C: with 2.79 M entries and D:, which it cannot be
told not to).

## Headline numbers at 1.1 M entries (syn-1m)

| | Everything 1.5 | goz 0.7.2 |
|---|---:|---:|
| Cold index | 5.0 / 5.6 s | 10.7 / 9.6 s |
| Warm start | **1.0 s** (loads its database) | 9.6 s (rebuilds every volume) |
| Private memory, idle | 83 MB (76 MB per 1 M entries) | 79 MB (72 MB per 1 M entries) |
| Working set, idle | 110 MB | 76 MB |
| Count or first page, whole volume, net of start-up | 4–62 ms | 5–28 ms |
| Every result of `e` (612 k rows) to a null sink, net | 5.7 s | 0.39 s |
| New file visible to a query | ≤ ~90 ms | ≤ ~95 ms |

## What we learned

1. **Query speed is not where the competition is.** On whole-volume
   queries both tools answer counts and first pages within a few tens of
   milliseconds of starting the client, at 1.1 M entries. Our CLI method
   cannot separate them further: starting `es.exe` alone costs 120–170 ms on
   this machine, `goz.exe` 35–50 ms. This confirms ASSESSMENT.md §1: raw
   filename query speed is table stakes, not a differentiator.

2. **Restart is the clearest gap, and Everything sets the bar.** Everything
   is back in 1.0 s for 1.1 M entries because it loads a database; goz needs
   9.6 s because it keeps nothing on disk and rebuilds every volume (here
   2.8 M entries on C: as well). InstantSearch's snapshot + journal replay
   must match Everything's ~1 s per million entries, not merely beat goz.

3. **Memory: both are near 75 MB per million entries.** Everything 76 MB,
   goz 72 MB (goz's own accounting says 70 MB for the T: index, which agrees
   with our measured delta). goz trims its working set, so it looks smaller in
   Task Manager. Our provisional target of ≤ 100 MB per million is too loose.

4. **Cold indexing: Everything is about twice as fast as goz here.** 5.0 s
   against 10 s for 1.1 M entries. Both read the file table in bulk; goz's
   FILE_LAYOUT pass also returns sizes, dates and every hard link. Its run on
   syn-100k gave 0.05 s once and 1.61 s the next time: the first is a timing
   artefact (the volume was already complete when goz first listed it), so
   small-dataset cold-index numbers for goz are unreliable.

5. **Folder-scoped search is goz's weak spot at this size; whole-volume is
   not.** Limited with `-path` to a folder holding all 1.1 M entries, goz
   walks the folder's subtree: up to 225 ms for `e`, where Everything stays
   near 0. goz documents this trade (cost tracks the folder) and real folders
   are far smaller, so this is its worst case, not its typical case.

6. **Output speed differs ten-fold.** Writing every result is 6–17× faster
   with goz (1.1 M rows in 0.6 s against 10.2 s). It matters for exports and
   scripting, not for a UI that shows one page.

7. **The two tools agree on results.** Folder-scoped match counts are
   identical for all 33 query × dataset combinations. Whole-volume counts
   differ by 12–24 entries per volume (goz lists more of the volume's own
   system entries) and once by a single file on `size:>1gb`, which needs a
   look before goz is used as a differential-test oracle.

8. **Update latency is below what we can measure.** Both show a new file
   in about 90–100 ms, which is one client start-up: the real figure is
   lower. Measuring it properly needs in-process clients.

## Changes to the plan

Proposed revisions to the provisional targets in ASSESSMENT.md §7.3, now
that there is evidence:

| Metric | Was | Proposed | Why |
|---|---|---|---|
| Warm start | ≤ 3 s for 5 M | ≤ 1 s per 1 M entries | Everything does 1.0 s for 1.1 M |
| Initial index | ≤ 8 s per 1 M | ≤ 5 s per 1 M | Everything does 5.0 s for 1.1 M; goz 10 s |
| Committed RAM, idle | ≤ 100 MB per 1 M | ≤ 75 MB per 1 M | both competitors are at 72–76 |
| Query latency | in-process targets | unchanged, but measure in process | the CLI cannot resolve them |

Follow-ups for Phase 2:

- Time queries **in process** for all three engines: Everything through its
  SDK / IPC, goz through its named-pipe protocol, ours directly. That
  removes the 35–170 ms start-up noise that hides everything below it.
- Measure update latency the same way.
- Look into the one-file `size:>1gb` difference between the tools.
- Run the same benchmark on the real C: drive (2.8 M entries) for a
  non-synthetic check, read-only.
