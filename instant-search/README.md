# InstantSearch

A local-first search tool for Windows: files, apps, settings and document
contents in one search box, with structured queries such as "large videos
older than 6 months".

Status: the search window (`instantsearch`) stays in the tray and comes up with
Alt+Space; it and the `is` command line find apps, Windows settings and files
(through goz) and open them.

- [docs/ASSESSMENT.md](docs/ASSESSMENT.md): research, architecture, roadmap.
- [docs/decisions/](docs/decisions/): decisions that changed the plan. Read
  [0001](docs/decisions/0001-goz-as-filename-engine.md) first: filename
  search comes from [goz](https://github.com/mustafaahci/goz), and our work
  goes into features.
- [bench/](bench/README.md): datasets, benchmark scripts and results.
- [RATTLE_SETUP.md](RATTLE_SETUP.md): the Rattle toolchain in WSL.

## Using it

Filename search needs goz's service. Install it once, from an elevated
terminal (it indexes every fixed NTFS volume and enlarges its USN journal):

```powershell
gozd install
```

Then, unelevated:

```powershell
instantsearch                  # starts the tray app and shows the window
                               # Alt+Space (or Ctrl+Alt+Space if taken) shows it again;
                               # Esc, opening something or clicking elsewhere hides it
is find vsc                    # apps, settings, then files: launcher-style matching
is find dark mode              # finds Settings > Colors through its keywords
is open bluetooth              # opens the best app or settings page
is status                      # goz's volumes and their state
is search ext:pdf invoice      # first 100 matches, goz/Everything syntax
is search --all size:>1gb
is content add C:\Users\me\Documents   # index the words inside documents there
is content search "quarterly report"  # files containing the phrase, with a snippet
is content refresh                   # pick up changes now (the background indexer
                                     # does this by itself while the tray app runs)
```

## Layout

| Crate | Builds | Role |
|---|---|---|
| `crates/is-goz` | everywhere (connects on Windows) | Client for `gozd` over its named pipe, using goz's own protocol codec. Checks the pipe belongs to the elevated daemon. |
| `crates/is-app` | everywhere (built for Windows) | `instantsearch`, the search window: egui with the OpenGL backend ([decisions/0002](docs/decisions/0002-egui-for-the-search-window.md)). Apps and settings rank on every keystroke; files (from goz) and content matches (from the content index) come from background threads. |
| `crates/is-cli` | everywhere | `is`, the command-line client |
| `crates/is-content` | everywhere | Content search: text from plain-text files, Office and OpenDocument files (ZIP + XML, capped) and PDFs, in a Tantivy index of the folders the user adds. Stores words, not text. PDFs are parsed by the `is-extract` worker process, killed and restarted after a 20 s timeout or a crash. `iscontent` is the background indexer: it watches the folders and re-reads only changed files, at idle priority. |
| `crates/is-providers` | everywhere (apps on Windows) | Installed apps (the shell's Applications folder) and Windows settings pages (`data/settings.tsv`, from Microsoft's ms-settings list), ranked with `is-core`'s matcher |
| `crates/is-core` | everywhere | Our own portable logic: the launcher-style matcher so far. No I/O, no Windows, no `unsafe`. |
| `crates/is-proto` | everywhere | Protocol between our own processes (UI, content indexer) |
| `crates/is-winfs` | Windows (empty elsewhere) | Thin `unsafe` Win32 layer: sparse files, the Applications folder (COM), the single running copy (named mutex and event) |
| `crates/is-bench` | everywhere | `isbench`: seeded benchmark datasets (see [bench/README.md](bench/README.md)) |

The tray menu has Show, Start with Windows (written to the registry only
when ticked) and Quit. A second `instantsearch` brings up the running copy.
The tray app starts the background content indexer (`iscontent`) and stops it
on Quit; a new or changed file is searchable about 2 s later. From three
characters on, the window also lists up to five files whose contents match
("In file"), with a snippet, below apps, settings and file names.

Rules the build enforces:

- `unsafe` is forbidden everywhere except `is-winfs`, where every block needs
  a `// SAFETY:` comment.
- Win32 calls stay in `is-winfs`: `unsafe` is forbidden everywhere else, and no
  Win32 call is possible without it. Only `is-providers`, `is-app` and
  `is-bench` may depend on `is-winfs` (`deny.toml`).
- Dependencies must have permissive licences, with two narrow exceptions:
  font licences for egui's fallback fonts, and MPL-2.0 for the unmodified
  helper `option-ext`. They come from crates.io, except goz, which is a git
  dependency pinned to a release tag (`deny.toml`).

## Commands

Run from this folder. The toolchain is pinned in `rust-toolchain.toml`.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check          # needs: cargo install cargo-deny --locked
cargo test -p is-cli -- --ignored   # live test: needs gozd running
```

CI (`.github/workflows/instant-search.yml` at the repository root) runs the
first three on Windows and Linux, and cargo-deny on Linux.
