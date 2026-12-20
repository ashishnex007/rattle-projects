# Benchmarks

How InstantSearch is measured against Everything and goz
(docs/ASSESSMENT.md §7). Results live in `results/<date>/`, each with a
README.md generated from the raw JSON beside it.

## Datasets

`isbench gen` (crate `crates/is-bench`) plans a synthetic tree from a seed
and writes it to disk. The same seed gives the same dataset on every OS: the
model is integer-only, and its tests pin fingerprints that CI checks on
Windows and Linux. Files are **sparse**, so sizes are realistic (median
~16 KB, a few multi-GB videos) but take almost no disk space.

| Dataset | Files | Folders | Distinct file names | Volume | VHDX on disk |
|---|---:|---:|---:|---|---:|
| syn-100k | 100,000 | 10,000 | 31.8% | R: | ~0.3 GB |
| syn-500k | 500,000 | 50,000 | 20.7% | S: | ~0.8 GB |
| syn-1m | 1,000,000 | 100,000 | 16.3% | T: | ~1.5 GB |

All use `--seed 1`. Each gets its own NTFS virtual disk, so indexers read a
real MFT and USN journal. The manifest (`D:\isbench\<dataset>.manifest.tsv`)
lists every entry with its size and date: it is the ground truth.

## Running the baselines

From an elevated PowerShell in `bench/scripts`, once:

```powershell
.\disks.ps1 -Action Create -Dataset all          # D:\isbench\syn-*.vhdx as R:, S:, T:
# then, unelevated, from instant-search/:
cargo run --release -p is-bench -- gen --files 100000 --seed 1 --manifest D:\isbench\syn-100k.manifest.tsv --out R:\data
# (500000 -> S:\data, 1000000 -> T:\data)
.\setup-everything.ps1                           # portable Everything, instance "isbench", R:/S:/T: only
```

Tools go in `D:\isbench\tools\` (`everything\`, `es\`, `goz\`), each checked
against its published SHA-256 or Authenticode signature. Versions used are
recorded in each results README.

Each benchmark session, elevated:

```powershell
.\disks.ps1 -Action Attach -Dataset all          # attachments drop at reboot
.\run-baseline.ps1 -Tool everything
.\run-baseline.ps1 -Tool goz
.\summarize.ps1 -Results ..\results\<date>
```

## What is measured, and how

- **Cold index**: Everything from process start with no database; goz from
  the moment it lists the newly attached volume (C: and D: already indexed).
  Done when a query returns every entry in the manifest.
- **Warm start**: restart until the volume answers completely. goz keeps no
  index on disk, so this is a full rebuild for it.
- **Memory**: private bytes and working set, idle after indexing. goz always
  indexes C: and D: too, so its baseline before the disk is attached is
  subtracted.
- **Queries**: 11 queries × 3 modes (count only, first 100 by name, all
  results), each a fresh `es.exe` / `goz.exe` process scoped with `-path`.
  10 timed runs after 2 warm-ups; median and p95. The client's start-up cost
  is measured separately and subtracted in the tables.
- **Update latency**: create a file, time until a query finds it.

Known limits: on this machine starting `es.exe` costs ~120 ms (`goz.exe`
~45 ms), so CLI timings cannot resolve query costs of a few milliseconds.
In-process timings through each tool's IPC come in Phase 2.

## Safety

- `disks.ps1` only touches the VHDX files it names, refuses to overwrite one,
  and refuses a drive letter in use.
- `isbench gen` refuses to write into a folder that is not empty.
- The portable Everything runs as its own named instance with its own
  settings and database, so an installed Everything is never touched.
- goz has no setting to skip volumes: it also indexes C: and D:, and enlarges
  their USN journals to about 1/4096 of the volume (about 116 MB here).
  Reversible with `fsutil usn createjournal m=33554432 a=4194304 C:`.
