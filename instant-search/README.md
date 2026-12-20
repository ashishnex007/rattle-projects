# InstantSearch

A fast, local-first search engine for Windows. Status: **Phase 0**, a
workspace skeleton with CI. Nothing searches yet.

Start with [docs/ASSESSMENT.md](docs/ASSESSMENT.md): the research,
architecture and roadmap. [RATTLE_SETUP.md](RATTLE_SETUP.md) covers the
Rattle toolchain in WSL.

## Layout

| Crate | Builds | Role |
|---|---|---|
| `crates/is-core` | everywhere | Index, query engine, snapshot format, record parsers. No I/O, no Windows, no `unsafe`. |
| `crates/is-proto` | everywhere | Wire protocol between the service and its clients |
| `crates/is-winfs` | Windows (empty elsewhere) | Thin `unsafe` Win32 layer. Never parses record contents. |
| `crates/is-service` | Windows | `isd`, the filename engine service |
| `crates/is-cli` | everywhere | `is`, the command-line client |
| `crates/is-bench` | everywhere | `isbench`: seeded benchmark datasets (see [bench/README.md](bench/README.md)) |

The providers (apps, settings, bookmarks) and content-index crates arrive
with Phases 3 and 4.

Rules the build enforces:

- `unsafe` is forbidden everywhere except `is-winfs`, where every block needs
  a `// SAFETY:` comment.
- Only `is-winfs` may depend on `windows-sys`, and only `is-service` and
  `is-bench` may depend on `is-winfs` (`deny.toml`).
- Dependencies must have permissive licences (`deny.toml`).

## Commands

Run from this folder. The toolchain is pinned in `rust-toolchain.toml`.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check          # needs: cargo install cargo-deny --locked
```

CI (`.github/workflows/instant-search.yml` at the repository root) runs the
first three on Windows and Linux, and cargo-deny on Linux.
