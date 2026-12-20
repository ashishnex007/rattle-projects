# InstantSearch

A local-first search tool for Windows: files, apps, settings and document
contents in one search box, with structured queries such as "large videos
older than 6 months".

Status: the `is` command line finds apps, Windows settings and files (through
goz) and opens apps and settings. No search window yet.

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
is find vsc                    # apps, settings, then files: launcher-style matching
is find dark mode              # finds Settings > Colors through its keywords
is open bluetooth              # opens the best app or settings page
is status                      # goz's volumes and their state
is search ext:pdf invoice      # first 100 matches, goz/Everything syntax
is search --all size:>1gb
```

## Layout

| Crate | Builds | Role |
|---|---|---|
| `crates/is-goz` | everywhere (connects on Windows) | Client for `gozd` over its named pipe, using goz's own protocol codec. Checks the pipe belongs to the elevated daemon. |
| `crates/is-cli` | everywhere | `is`, the command-line client |
| `crates/is-providers` | everywhere (apps on Windows) | Installed apps (the shell's Applications folder) and Windows settings pages (`data/settings.tsv`, from Microsoft's ms-settings list), ranked with `is-core`'s matcher |
| `crates/is-core` | everywhere | Our own portable logic: the launcher-style matcher so far. No I/O, no Windows, no `unsafe`. |
| `crates/is-proto` | everywhere | Protocol between our own processes (UI, content indexer) |
| `crates/is-winfs` | Windows (empty elsewhere) | Thin `unsafe` Win32 layer: sparse files, the Applications folder (COM) |
| `crates/is-bench` | everywhere | `isbench`: seeded benchmark datasets (see [bench/README.md](bench/README.md)) |

The search window and the content index arrive in later phases.

Rules the build enforces:

- `unsafe` is forbidden everywhere except `is-winfs`, where every block needs
  a `// SAFETY:` comment.
- Only `is-winfs` (and goz's own `goz-winfs`) may depend on `windows-sys`,
  only `is-winfs` on `windows`, and only `is-providers` and `is-bench` on
  `is-winfs` (`deny.toml`).
- Dependencies must have permissive licences, and come from crates.io, except
  goz, which is a git dependency pinned to a release tag (`deny.toml`).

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
