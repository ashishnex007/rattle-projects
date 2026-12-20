# InstantSearch

A local-first search launcher for Windows. Press **Alt+Space**, type, and
one window finds:

- **apps** (desktop programs and Store apps),
- **Windows settings pages** ("dark mode" finds Colors),
- **files and folders by name**, across every drive, through
  [goz](https://github.com/mustafaahci/goz),
- **files by the words inside them**: text, code, Markdown, HTML, PDF,
  Word, Excel, PowerPoint and OpenDocument, in folders you choose.

Everything runs on your PC. Nothing is sent anywhere, and there is no
telemetry.

## Contents

- [What works today](#what-works-today)
- [Quick start](#quick-start)
- [Using the window](#using-the-window)
- [The command line](#the-command-line)
- [Where things live, and removing them](#where-things-live-and-removing-them)
- [How fast it is](#how-fast-it-is)
- [Development](#development)

## What works today

| Feature | How |
|---|---|
| Search window on a global hotkey | Alt+Space (Ctrl+Alt+Space if another program holds Alt+Space). Lives in the tray; one copy per session. |
| Apps | Everything in the Start menu's "All apps", desktop and Store. Launcher-style matching: `vsc` finds Visual Studio Code, `calc` Calculator. |
| Settings | 155 Settings pages from Microsoft's list, with everyday keywords (`wallpaper`, `uninstall`, `wifi`). |
| File names | Through goz's service: every fixed NTFS drive, kept current from the USN change journal. goz's filters work: `ext:pdf invoice`, `size:>1gb`, `dm:2024`. |
| Words inside files | Folders you add. Plain text and code, HTML, PDF, DOCX, XLSX, PPTX, ODT, ODS, ODP. Results show a snippet. |
| Keeping content current | A background indexer watches your folders: a new or changed file is searchable about 2 s later. It runs at idle priority and ends with the tray app. |
| Start with Windows | A tick in the tray menu. |

**Not built yet:** plain-English queries such as "large videos older than 6
months" (use goz's `ext:` / `size:` / `dm:` filters for now), file previews,
the Explorer context menu, browser bookmarks and history.

## Quick start

### 1. Build it

You need Windows 10 or 11, [Rust](https://rustup.rs) and the Visual Studio
C++ Build Tools. From this folder:

```powershell
cargo build --release --workspace
```

The programs land in `target\release\`, and must stay together there:

| Program | What it is |
|---|---|
| `instantsearch.exe` | The search window and tray app: the one you run. |
| `iscontent.exe` | The background content indexer (the tray app starts it). |
| `is-extract.exe` | Reads PDFs in a separate process, so a bad PDF cannot crash anything. |
| `is.exe` | The command line. |

### 2. File-name search: install goz (optional, once)

Without goz, the window still finds apps, settings and words inside files.
For file names everywhere, download goz from its
[releases page](https://github.com/mustafaahci/goz/releases) and install its
service from an **elevated** terminal:

```powershell
gozd install
```

It runs as a Windows service, indexes every fixed NTFS drive, and enlarges
each drive's USN change journal (to about 1/4096 of the drive).
`gozd uninstall` removes it.

### 3. Words inside files: choose folders (optional)

```powershell
target\release\is.exe content add "$env:USERPROFILE\Documents"
```

Repeat for any folder. The first index reads every supported file, which
takes a while on a big folder (it is limited by the disk and the virus
scanner). After that, the background indexer keeps it current by itself.
Folders named `.git`, `node_modules`, `target` and similar are skipped.

### 4. Run it

```powershell
target\release\instantsearch.exe
```

The window opens and a blue magnifier appears in the tray. From then on:
**Alt+Space**. To have it start when you log in, tick **Start with Windows**
in the tray menu. Running `instantsearch.exe` again just brings up the copy
already running.

Tip: "Start with Windows" remembers where the program is. Before ticking
it, copy the four programs to a folder of their own and run them from there,
so a rebuild or `cargo clean` cannot break it:

```powershell
$to = "$env:LOCALAPPDATA\Programs\InstantSearch"
New-Item -ItemType Directory -Force $to | Out-Null
Copy-Item target\release\instantsearch.exe, target\release\iscontent.exe, target\release\is-extract.exe, target\release\is.exe $to
& "$to\instantsearch.exe"
```

## Using the window

Type. Results come in sections, best match selected:

1. **App** and **Setting**: at once, on every keystroke.
2. **File** and **Folder**: names, from goz, a moment later.
3. **In file**: files whose contents match (from three characters on),
   with a snippet. A file already listed by name is not repeated.

| Key | Does |
|---|---|
| Up / Down | Move the selection |
| Enter | Open the app, settings page or file (a click does the same) |
| Ctrl+Enter | Show a file in Explorer, selected |
| Ctrl+Shift+C | Copy the file's path |
| Esc | Hide the window (also when you click elsewhere) |
| Alt+Space | Show or hide the window |

The **tray menu** (right-click the magnifier) has **Show**, **Start with
Windows** (writes a registry value only when ticked) and **Quit**, which
also stops the background indexer. A left-click shows the window.

If goz is not running, the window says so at the bottom and everything else
still works.

## The command line

`is.exe` does the same searches in a terminal (exit codes: 0 ok, 1 failure,
2 usage error).

```powershell
is find vsc                        # apps, settings, then files
is find dark mode                  # Settings > Colors, through its keywords
is open bluetooth                  # open the best app or settings page

is search ext:pdf invoice          # file names, first 100 (goz/Everything syntax)
is search --all size:>1gb dm:2024  # every match
is status                          # goz's drives and their state

is content add C:\Notes            # index the words in a folder
is content search "quarterly report" -draft   # phrases, -exclusions; all words must match
is content refresh                 # pick up changes now
is content status                  # indexed folders and file count
```

## Where things live, and removing them

| What | Where |
|---|---|
| Content index, folder list, indexer log | `%LOCALAPPDATA%\InstantSearch\content\` (`roots.txt` lists the folders; `indexer.log` says what the indexer did) |
| Start with Windows | Registry value `InstantSearch` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, only if ticked |
| File-name index | Inside goz's service (in memory; it keeps nothing on disk) |

To remove everything: untick **Start with Windows**, **Quit** from the tray,
delete `%LOCALAPPDATA%\InstantSearch`, and run `gozd uninstall` from an
elevated terminal if you installed goz. To stop indexing one folder, remove
its line from `roots.txt`.

## How fast it is

Measured on a Ryzen 5 5600H laptop. Details in [bench/](bench/README.md).

| | Measured |
|---|---|
| File-name search, 1.1 M files (goz) | 5–28 ms; Everything 1.5: 4–62 ms |
| Content search, 25,310 files | 0.5–1.3 ms per query |
| New or changed file searchable by content | ~2.3 s |
| Content indexing | ~1,500 files/s once files are cached; ~117 files/s on a first read |
| Hotkey to window | ~100 ms (eframe's floor for a hidden window) |
| Memory | window ~97 MB private; idle indexer ~7 MB |

File-name search is as fast as Everything because it **is** goz, which
measured level with Everything. goz is slower to restart (it rebuilds its
index, ~10 s per million files, where Everything loads a saved one in ~1 s).
What InstantSearch adds is apps, settings and document contents in the same
window.

## Development

### Documents

- [docs/ASSESSMENT.md](docs/ASSESSMENT.md): research, architecture, roadmap.
- [docs/decisions/](docs/decisions/): decisions that changed the plan.
  [0001](docs/decisions/0001-goz-as-filename-engine.md): goz provides
  filename search. [0002](docs/decisions/0002-egui-for-the-search-window.md):
  the window is Rust and egui.
- [bench/](bench/README.md): datasets, benchmark scripts and results.
- [RATTLE_SETUP.md](RATTLE_SETUP.md): the Rattle toolchain in WSL.

### Layout

| Crate | Builds | Role |
|---|---|---|
| `crates/is-app` | everywhere (built for Windows) | `instantsearch`, the window and tray app: egui with the OpenGL backend. Apps and settings rank on every keystroke; files (from goz) and content matches (from the content index) come from background threads. |
| `crates/is-content` | everywhere | Content search: text extraction (plain text, Office and OpenDocument as capped ZIP + XML, PDF through the `is-extract` worker), a Tantivy index that stores words, not text, and `iscontent`, the background indexer. |
| `crates/is-providers` | everywhere (apps on Windows) | Installed apps (the shell's Applications folder) and Windows settings pages (`data/settings.tsv`), ranked with `is-core`'s matcher. |
| `crates/is-goz` | everywhere (connects on Windows) | Client for `gozd` over its named pipe, using goz's own protocol codec. Checks the pipe belongs to the elevated service. |
| `crates/is-cli` | everywhere | `is`, the command line. |
| `crates/is-core` | everywhere | Portable logic: the launcher-style matcher. No I/O, no Windows, no `unsafe`. |
| `crates/is-winfs` | Windows (empty elsewhere) | The thin `unsafe` Win32 layer: the Applications folder (COM), the single running copy (named mutex and event), background priority, a job object that ends child processes with ours, sparse files. |
| `crates/is-proto` | everywhere | Protocol constants for our own processes. |
| `crates/is-bench` | everywhere | `isbench`: seeded benchmark datasets. |

### Rules the build enforces

- `unsafe` is forbidden everywhere except `is-winfs`, where every block needs
  a `// SAFETY:` comment. So Win32 calls stay in `is-winfs`.
- Only `is-providers`, `is-app`, `is-content` and `is-bench` may depend on
  `is-winfs` (`deny.toml`).
- Dependencies must have permissive licences, with two narrow exceptions:
  font licences for egui's fallback fonts, and MPL-2.0 for the unmodified
  helper `option-ext`. They come from crates.io, except goz, a git dependency
  pinned to a release tag (`deny.toml`).

### Checks

Run from this folder. The toolchain is pinned in `rust-toolchain.toml`.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check                     # needs: cargo install cargo-deny --locked
cargo test -p is-cli -- --ignored    # live test: needs gozd running
```

CI (`.github/workflows/instant-search.yml` at the repository root) runs the
first three on Windows and Linux, and cargo-deny on Linux.
